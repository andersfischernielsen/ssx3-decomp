//! `soundsys_18` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-soundsys-18`): the boost
//! meter sound update (`SSXAudioSystem_UpdateBoostMeterSounds`).
//!
//! The audio system, the bank monitor and its push queue, the two rider slots and the race
//! module stay in guest RAM at their addresses and layouts because the remaining sound code is
//! still register-level; fields are accessed through named offsets (the rider through the typed
//! `Rider`). Calls to every other
//! function stay calls by address (`gcall` / `call_ptr`, with whole 64-bit registers prepared
//! where a callee takes the 64-bit timer key or gain pointer), so the call logs match the old
//! body's (the virtual BE interface calls included). The monitor and sound root are
//! virtual-base words (`cBankSys::_vb$12cBankManager` at `+0`, `cMusicSys::_vb$10cStreamSys` at
//! `+0x118` and the stream system's own first word), read with `audio_vbase`/`vbase`: the typed
//! words once the creator adopted them.
//!
//! Floats: the boost-level (`cur / max * 10`) and half-step (`step * 2`) floors,
//! `cvt.w.s`/`cvt.s.w` round-trips and the sign comparison all use `FpuF32` in the old operation
//! order, with the floor adjust (`f0 = 1.0`, `f1 -= 1.0`) bit-exact. The floor values and the
//! FPU condition bit are also left in `f0`/`f1`/`f2`/`fcc` at the old points.
//!
//! Not reproduced on purpose: cycle charges, the guest stack frame and register saves, the
//! `mult` LO/HI leftovers, the `v0` leftovers of the void function, event delivery's cycle
//! bookkeeping and the old back-edge event check of the slot loop, and stale
//! argument lanes the old body leaves for callees that do not read them. No guest-stack scratch
//! is used. Kernel services: none (the sound lock and audio work are guest calls).

use crate::abi::{arg, set_fcc};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use crate::soundsys_10::{bm, bm_mut, set_position, table_set};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{SsxAudio, audio_vbase, read_audio, with_audio};
use ssx3_game_base::race::{Ai, GameModule, read_hud_fx, read_metrix, read_rider};
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const IS_REPLAY_PLAYING: u32 = 0x0028_8ae0;
const BE_GET_BE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
const UPDATE_BOOST_METER_SOUNDS: u32 = 0x0029_ab40;
const GET_RACE_MAN: u32 = 0x0028_b1d8;
const GET_GAME_MODULE: u32 = 0x0028_b1c8;
const REPLAY_BUSY: u32 = 0x0027_0280;
const GET_CHANNEL_GAIN: u32 = 0x0028_7968;
const ADD_TIMER: u32 = 0x002a_dca0;
const MEMSET: u32 = 0x0041_6210;
const PLAY_PUSHED: u32 = 0x0029_06b8;

// --- Guest state and offsets. ------------------------------------------------------------------

/// `SSXAudioSystem`: the bank manager's virtual-base word (`+0`), the push bank/sample tables
/// (`+4`/`+8`), the stream system's virtual-base word (`+0x118`, whose own first word names the
/// owner monitor), and the per-slot boost-meter words: the last level
/// (`+0x5fe0`, int[2]), the next timer pitch (`+0x5fe8`, u16[2]) and the last half step
/// (`+0x5fec`, int[2]).
#[cfg(test)]
const SYS_MONITOR: u32 = SsxAudio::BANK_SYS_VBASE;
#[cfg(test)]
const SYS_PUSH_BANK: u32 = 0x4;
#[cfg(test)]
const SYS_PUSH_SAMPLE: u32 = 0x8;
#[cfg(test)]
const SYS_SND_ROOT: u32 = SsxAudio::MUSIC_SYS_VBASE;
const SYS_LAST_LEVEL: u32 = 0x5fe0;
const SYS_TICK_PITCH: u32 = 0x5fe8;
const SYS_LAST_STEP: u32 = 0x5fec;

/// The rider's meter object: the meter pointer (`+0x1b0`); the meter's values record (`+0x3a8`):
/// max (`+4`) and current (`+8`).
const METER_VALUES: u32 = 0x3a8;

/// The race manager's rider pointer slots (`+0x28`), the game module's replay pointer
/// (`+0x28`) and race state (`+0x214`), the gp-relative race flags word (`gp - 0x6a0`).
#[cfg(test)]
const RACE_MAN_RIDERS: u32 = 0x28;
#[cfg(test)]
const MODULE_REPLAY: u32 = 0x28;
#[cfg(test)]
const MODULE_STATE: u32 = 0x214;
const GP_RACE_FLAGS: u32 = 0x6a0;

/// The split-screen mode byte (2: two riders) and the 64-bit timer callback key (`.rodata`).
const PLAYER_MODE: u32 = 0x0053_5c11;
const TIMER_KEY_ADDR: u32 = 0x004a_36c0;

/// The bank monitor's push queue (`monitor + 0x1d8`): the 24-byte template (`+0x1dc`), the push
/// count (`+0x1f4`), the inline handle array (`+0x1fc`), the per-entry table pointers relative
/// to the queue (`+0x20` records, `+0x34`..`+0x84`), and the queue slot array (`+0x40`).
const PUSH_QUEUE: u32 = 0x1d8;
#[cfg(test)]
const PUSH_COUNT: u32 = 0x1f4;
const TEMPLATE0: u32 = 0x1dc;
const TEMPLATE1: u32 = 0x1e4;
const TEMPLATE2: u32 = 0x1ec;
#[cfg(test)]
const QUEUE_RECORDS: u32 = 0x20;
/// `queue + 0x1c` is the monitor's push count (`monitor + 0x1f4`).
#[cfg(test)]
const QUEUE_TABLE_34: u32 = 0x34;
#[cfg(test)]
const QUEUE_TABLE_38: u32 = 0x38;
#[cfg(test)]
const QUEUE_TABLE_3C: u32 = 0x3c;
const QUEUE_SLOTS: u32 = 0x40;
#[cfg(test)]
const QUEUE_TABLE_60: u32 = 0x60;
#[cfg(test)]
const QUEUE_TABLE_64: u32 = 0x64;
#[cfg(test)]
const QUEUE_TABLE_68: u32 = 0x68;
#[cfg(test)]
const QUEUE_TABLE_6C: u32 = 0x6c;
#[cfg(test)]
const QUEUE_TABLE_70: u32 = 0x70;
#[cfg(test)]
const QUEUE_TABLE_74: u32 = 0x74;
#[cfg(test)]
const QUEUE_TABLE_78: u32 = 0x78;
#[cfg(test)]
const QUEUE_TABLE_7C: u32 = 0x7c;
#[cfg(test)]
const QUEUE_TABLE_80: u32 = 0x80;
#[cfg(test)]
const QUEUE_TABLE_84: u32 = 0x84;

const RECORD_SIZE: u32 = 24;
const TEN_F32: u32 = 0x4120_0000;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Call `target` with whole 64-bit `a0`..`a3` (unspecified lanes zeroed) and return the whole
/// 64-bit `v0`.
fn call_ret(c: &mut Cpu, target: u32, args: &[u64]) -> R<u64> {
    for i in 0..4 {
        c.g[A0 + i][0] = args.get(i).copied().unwrap_or(0);
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Call `target` with all eight argument registers (`a0`..`a3`, `t0`..`t3`).
fn call_words8(c: &mut Cpu, target: u32, args: [u64; 8]) -> R<()> {
    for (i, v) in args.into_iter().enumerate() {
        c.g[A0 + i][0] = v;
    }
    call_ptr(c, target, JOB_RA)
}

/// The inlined floor sequence: `cvt.w.s f1, f0; cvt.s.w f1, f1; c.lt.s f0, f1`, and when the
/// value is below the truncation, `f0 = 1.0`, `f1 = f1 - f0`. Returns the floor as a float.
fn floor_f0(c: &mut Cpu, x: FpuF32) -> FpuF32 {
    c.f[0] = x.0;
    let t = FpuF32::from_i32(x.to_i32());
    c.f[1] = t.0;
    let below = x.lt(t);
    set_fcc(c, below);
    if below {
        c.f[0] = FpuF32::ONE.0;
        let fl = t - FpuF32::ONE;
        c.f[1] = fl.0;
        fl
    } else {
        t
    }
}

/// `cvt.w.s f0, f1; mfc1 reg, f0`: return the integer floor and leave its bits in `f0`.
fn floor_to_int(c: &mut Cpu, fl: FpuF32) -> i32 {
    let v = fl.to_i32();
    c.f[0] = v as u32;
    v
}

/// The next timer pitch of slot `slot` (`boost_bar_pitch_mult`, the halfwords at `at`; a slot past
/// the two stays a guest read).
fn tick_pitch(c: &mut Cpu, this: u32, slot: u32, at: u32) -> u64 {
    match read_audio(c, this, |a| {
        a.boost_bar_pitch_mult.get(slot as usize).copied()
    }) {
        Some(v) => v as u64,
        None => c.lhu(at),
    }
}

/// Set the next timer pitch of slot `slot` (see [`tick_pitch`]).
fn set_tick_pitch(c: &mut Cpu, this: u32, slot: u32, at: u32, v: u16) {
    let typed = with_audio(c, this, |a| {
        a.boost_bar_pitch_mult
            .get_mut(slot as usize)
            .map(|p| *p = v)
    });
    if typed.is_none() {
        c.sh(at, v as u64);
    }
}

/// `boost_bar_previous_value[slot]` / `uber_sec_previous_value[slot]` (`slot_offset = 4 * slot`;
/// a slot past the two stays a guest read): `step` picks the second array.
fn last_value(c: &mut Cpu, this: u32, slot_offset: u32, step: bool) -> u32 {
    let slot = (slot_offset / 4) as usize;
    let typed = read_audio(c, this, |a| {
        let arr = if step {
            &a.uber_sec_previous_value
        } else {
            &a.boost_bar_previous_value
        };
        arr.get(slot).copied()
    });
    match typed.filter(|_| slot_offset.is_multiple_of(4)) {
        Some(v) => v as u32,
        None => {
            let base = if step { SYS_LAST_STEP } else { SYS_LAST_LEVEL };
            rd32(c, this.wrapping_add(base).wrapping_add(slot_offset))
        }
    }
}

/// Store [`last_value`].
fn set_last_value(c: &mut Cpu, this: u32, slot_offset: u32, step: bool, v: u32) {
    let slot = (slot_offset / 4) as usize;
    let typed = if slot_offset.is_multiple_of(4) {
        with_audio(c, this, |a| {
            let arr = if step {
                &mut a.uber_sec_previous_value
            } else {
                &mut a.boost_bar_previous_value
            };
            arr.get_mut(slot).map(|p| *p = v as i32)
        })
    } else {
        None
    };
    if typed.is_none() {
        let base = if step { SYS_LAST_STEP } else { SYS_LAST_LEVEL };
        wr32(c, this.wrapping_add(base).wrapping_add(slot_offset), v);
    }
}

// --- Boost-meter sounds. -----------------------------------------------------------------------

/// The meter tick: `GetChannelGainPtr(self, 9, 0)` then `BankMonitor_AddTimer(queue, 0x96,
/// key, gain, 0, 0x65, 0x7f, pitch[slot])`, and bump the rider's pitch by 0x100.
fn boost_meter_tick(c: &mut Cpu, this: u32, rider: u32, pitch_base: u32) -> R<()> {
    let root = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
    let owner = vbase(c, root);
    let queue = owner.wrapping_add(PUSH_QUEUE);
    let gain = call_ret(c, GET_CHANNEL_GAIN, &[sx(this), 9, 0])?;
    let slot = read_rider(c, rider, |x| x.view_index) as u32;
    let pitch_at = pitch_base.wrapping_add(slot.wrapping_shl(1));
    let key = Addr(TIMER_KEY_ADDR).read_u64_unaligned(c);
    let pitch = tick_pitch(c, this, slot, pitch_at);
    call_words8(
        c,
        ADD_TIMER,
        [sx(queue), 0x96, key, gain, 0, 0x65, 0x7f, pitch],
    )?;
    let slot = read_rider(c, rider, |x| x.view_index) as u32;
    let pitch_at = pitch_base.wrapping_add(slot.wrapping_shl(1));
    let pitch = sx((tick_pitch(c, this, slot, pitch_at) as u32).wrapping_add(0x100));
    set_tick_pitch(c, this, slot, pitch_at, pitch as u16);
    Ok(())
}

/// The second clamp stage of the pushed record's first byte: re-read the queue count through
/// `queue + 0x1c`, read the table-0x38 word, and return 0x7f when it is not below 127, else
/// the unsigned byte at the reloaded slot.
fn clamp_high(c: &mut Cpu, owner: u32, vals: u32) -> u32 {
    let at = vals.wrapping_add(bm(c, owner, |a| a.opts_inst as u32).wrapping_shl(2));
    if (c.lw(at) as i64) < 127 {
        let at = vals.wrapping_add(bm(c, owner, |a| a.opts_inst as u32).wrapping_shl(2));
        c.lbu(at) as u32
    } else {
        0x7f
    }
}

/// The inlined push-and-play of sound 0x68: add a record on `*self->monitor`'s queue from the
/// 24-byte template, zero the handle slot, fill the per-entry tables, clamp the record's first
/// byte from the owner queue's table, store the low 32 bits of the channel gain for bank 9 and
/// call `Audio_PlayPushedSound(self)`.
fn boost_meter_push_and_play(c: &mut Cpu, this: u32) -> R<()> {
    let monitor = audio_vbase(c, this, SsxAudio::BANK_SYS_VBASE);
    let queue = monitor.wrapping_add(PUSH_QUEUE);
    let count = bm(c, monitor, |a| a.opts_inst as u32).wrapping_add(1);
    bm_mut(c, monitor, |a| a.opts_inst = count as i32);
    let count = bm(c, monitor, |a| a.opts_inst as u32);
    let records = bm(c, monitor, |a| a.opts_current);
    let record = records.wrapping_add(count.wrapping_mul(RECORD_SIZE));
    let w0 = Addr(monitor.wrapping_add(TEMPLATE0)).read_u64_unaligned(c);
    let w1 = Addr(monitor.wrapping_add(TEMPLATE1)).read_u64_unaligned(c);
    let w2 = Addr(monitor.wrapping_add(TEMPLATE2)).read_u64_unaligned(c);
    Addr(record).write_u64_unaligned(c, w0);
    Addr(record.wrapping_add(8)).write_u64_unaligned(c, w1);
    Addr(record.wrapping_add(0x10)).write_u64_unaligned(c, w2);
    let count = bm(c, monitor, |a| a.opts_inst as u32);
    set_position(c, monitor, count, 0);
    table_set(c, monitor, |a| a.opts_pos_static, 4, 0, 0);
    // table 0x38 [cursor] = (s8) records[cursor].vol (the record's first byte).
    let count_a = bm(c, monitor, |a| a.opts_inst as u32);
    let records_a = bm(c, monitor, |a| a.opts_current);
    let src = records_a.wrapping_add(count_a.wrapping_mul(RECORD_SIZE));
    let dst = bm(c, monitor, |a| a.opts_base_vol).wrapping_add(count_a.wrapping_shl(2));
    let first = c.lb(src) as u32;
    wr32(c, dst, first);
    table_set(c, monitor, |a| a.opts_vol_control, 4, 0, 0);
    let count = bm(c, monitor, |a| a.opts_inst as u32);
    let slots = queue
        .wrapping_add(count.wrapping_shl(3))
        .wrapping_add(QUEUE_SLOTS);
    c.lend_at(&[slots], |c| call_ret(c, MEMSET, &[sx(slots), 0, 8]))?;
    table_set(c, monitor, |a| a.opts_ptr, 4, 0, 0);
    table_set(c, monitor, |a| a.opts_viewport, 4, 0, 0);
    table_set(c, monitor, |a| a.opts_vanish, 4, 0, 0);
    table_set(c, monitor, |a| a.opts_radius, 4, 0, 0);
    table_set(c, monitor, |a| a.opts_delay, 16, 4, 0);
    table_set(c, monitor, |a| a.opts_delay, 16, 0, 0x64);
    table_set(c, monitor, |a| a.opts_delay, 16, 8, 0x5a);
    table_set(c, monitor, |a| a.opts_delay, 16, 0xc, 0x32);
    table_set(c, monitor, |a| a.opts_external_vol, 4, 0, 0);
    table_set(c, monitor, |a| a.opts_two_player_pan, 4, 0, 0);
    table_set(c, monitor, |a| a.opts_two_player_side, 4, 0, 0);
    table_set(c, monitor, |a| a.opts_map_to_max_vol, 4, 0, 0x7f);
    table_set(c, monitor, |a| a.opts_close_on_end, 4, 0, 1);
    // self->pushBank[cursor] = 0; self->pushSample[cursor] = 0x68.
    let mon = audio_vbase(c, this, SsxAudio::BANK_SYS_VBASE);
    let bank_table = read_audio(c, this, |a| a.bank_sys_bank);
    let count = bm(c, mon, |a| a.opts_inst as u32);
    wr32(c, bank_table.wrapping_add(count.wrapping_shl(2)), 0);
    let mon = audio_vbase(c, this, SsxAudio::BANK_SYS_VBASE);
    let sample_table = read_audio(c, this, |a| a.bank_sys_patch);
    let count = bm(c, mon, |a| a.opts_inst as u32);
    wr32(c, sample_table.wrapping_add(count.wrapping_shl(2)), 0x68);
    // (*self->sndRoot)'s queue: table 0x38 [cursor] = 0x7f, then clamp the new record's first
    // byte from that table.
    let root = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
    let owner = vbase(c, root);
    let count = bm(c, owner, |a| a.opts_inst as u32);
    let vals = bm(c, owner, |a| a.opts_base_vol);
    wr32(c, vals.wrapping_add(count.wrapping_shl(2)), 0x7f);
    let count = bm(c, owner, |a| a.opts_inst as u32);
    let idx = bm(c, owner, |a| a.opts_inst as u32);
    let vals = bm(c, owner, |a| a.opts_base_vol);
    let records = bm(c, owner, |a| a.opts_current);
    let record = records.wrapping_add(count.wrapping_mul(RECORD_SIZE));
    let at = vals.wrapping_add(idx.wrapping_shl(2));
    let v = c.lw(at) as i64;
    let result: u32;
    if v < 127 {
        let at = vals.wrapping_add(bm(c, owner, |a| a.opts_inst as u32).wrapping_shl(2));
        let v2 = c.lw(at) as i64;
        if v2 < 0 {
            result = 0;
        } else {
            result = clamp_high(c, owner, vals);
        }
    } else {
        result = clamp_high(c, owner, vals);
    }
    c.sb(record, result as u64);
    // monitor->pushGain[cursor] = GetChannelGainPtr(self, 9, 0); play.
    let root = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
    let gain = call_ret(c, GET_CHANNEL_GAIN, &[sx(this), 9, 0])?;
    let owner = vbase(c, root);
    let count = bm(c, owner, |a| a.opts_inst as u32);
    let gains = bm(c, owner, |a| a.opts_vol_control);
    wr32(c, gains.wrapping_add(count.wrapping_shl(2)), gain as u32);
    call_ret(c, PLAY_PUSHED, &[sx(this), sx(owner), sx(gains)])?;
    Ok(())
}

/// The step-sound conditions: `f470 < 0`, race-flag bit 0 clear, replay not busy, module state 4;
/// then push and play sound 0x68.
fn boost_meter_step_sound(c: &mut Cpu, this: u32, rider: u32) -> R<()> {
    let sign = FpuF32(read_rider(c, rider, |x| x.finish_time.to_bits()));
    c.f[1] = sign.0;
    c.f[0] = FpuF32::ZERO.0;
    let non_negative = FpuF32::ZERO.le(sign);
    set_fcc(c, non_negative);
    let mut enabled = !non_negative;
    let gp = c.g[GP][0] as u32;
    let flags = rd32(c, gp.wrapping_sub(GP_RACE_FLAGS)) & 1;
    if flags != 0 {
        enabled = false;
    } else {
        let module = call_ret(c, GET_GAME_MODULE, &[])? as u32;
        let replay = c.read_object::<GameModule, _>(module, |g| g.replay);
        let busy = call_ret(c, REPLAY_BUSY, &[sx(replay)])?;
        if busy != 0 {
            enabled = false;
        }
    }
    let module = call_ret(c, GET_GAME_MODULE, &[])? as u32;
    let state = c.read_object::<GameModule, _>(module, |g| g.current_state_id) as u32;
    if state != 4 {
        enabled = false;
    }
    if enabled {
        boost_meter_push_and_play(c, this)?;
    }
    Ok(())
}

/// The AI's rider pointer for the slot at `slot_offset` (`4 * slot`); a slot past the AI's six
/// riders halts.
fn race_rider(c: &mut Cpu, race: u32, slot_offset: u32) -> R<u32> {
    let index = (slot_offset / 4) as usize;
    if !slot_offset.is_multiple_of(4) || index >= 6 {
        c.fatal(
            UPDATE_BOOST_METER_SOUNDS,
            "SSXAudioSystem_UpdateBoostMeterSounds: rider slot past the AI's six riders",
        );
        return Err(Unwound);
    }
    Ok(c.read_object::<Ai, _>(race, |a| a.riders[index]))
}

/// One rider slot (`slot_offset = 4 * slot`): skip non-human or non-local riders; otherwise
/// update the slot's boost level (ticking the timer when it rose above zero), store it, update
/// the half-step floor and trigger the step sound on the transition.
fn boost_meter_rider(c: &mut Cpu, this: u32, slot_offset: u32, pitch_base: u32) -> R<()> {
    let race = call_ret(c, GET_RACE_MAN, &[])? as u32;
    let rider = race_rider(c, race, slot_offset)?;
    let (human, local) = read_rider(c, rider, |x| (x.is_human, x.is_local));
    if human == 0 || local == 0 {
        return Ok(());
    }
    let race = call_ret(c, GET_RACE_MAN, &[])? as u32;
    let rider = race_rider(c, race, slot_offset)?;

    // The boost meter: level = floor(cur / max * 10).
    let owner = read_rider(c, rider, |x| x.metrix);
    let meter = read_metrix(c, owner, |x| x.hu_dfx);
    let values = if meter == 0 {
        0
    } else {
        meter.wrapping_add(METER_VALUES)
    };
    c.f[2] = TEN_F32;
    let (max, cur) = read_hud_fx(c, values, |f| {
        (FpuF32::from_f32(f.max_decay), FpuF32::from_f32(f.cur_decay))
    });
    c.f[1] = max.0;
    let x = cur.div(max) * FpuF32(c.f[2]);
    let fl = floor_f0(c, x);
    let level = floor_to_int(c, fl) as i64;
    let last = sx(last_value(c, this, slot_offset, false)) as i64;
    if last < level && level > 0 {
        boost_meter_tick(c, this, rider, pitch_base)?;
    }
    set_last_value(c, this, slot_offset, false, level as u32);

    // The half step: w = floor(f2F0 * 2).
    let step = FpuF32(read_rider(c, rider, |x| x.uber_timer.to_bits()));
    let fl = floor_f0(c, step + step);
    let w = floor_to_int(c, fl) as i64;
    if w > 0 {
        let prev = (last_value(c, this, slot_offset, true).wrapping_sub(1)) as i32 as i64;
        if w == prev && w < 13 && ((w & 1) == 0 || w < 5) {
            boost_meter_step_sound(c, this, rider)?;
        }
    }
    set_last_value(c, this, slot_offset, true, w as u32);
    Ok(())
}

/// `void SSXAudioSystem_UpdateBoostMeterSounds(SSXAudioSystem* self)` (0x29ab40): while no
/// replay plays, loop over one or two rider slots (split-screen mode byte 2); for each local
/// human rider update its boost level (a rise above zero queues a meter timer at pitch[slot],
/// bumped by 0x100 there) and its half-step floor (the step sound plays on the drop by one half
/// step in 1..12, skipping odd 5..11, under the sign/flag/replay/race-state checks).
pub fn ssx_audio_system_update_boost_meter_sounds(c: &mut Cpu, this: u32) -> R<()> {
    let replay = call_ret(c, IS_REPLAY_PLAYING, &[sx(this)])?;
    if replay != 0 {
        return Ok(());
    }
    let be = call_ret(c, BE_GET_BE, &[])?;
    call_ret(c, BE_GET_INTERFACE, &[be, 0])?;
    let mode = c.lb(PLAYER_MODE) as u32;
    let mut slots_left: i32 = if mode == 2 { 2 } else { 1 };
    let pitch_base = this.wrapping_add(SYS_TICK_PITCH);
    let mut slot_offset: u32 = 0;
    loop {
        boost_meter_rider(c, this, slot_offset, pitch_base)?;
        slots_left -= 1;
        let more = slots_left != 0;
        slot_offset = slot_offset.wrapping_add(4);
        if !more {
            break;
        }
    }
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_ssx_audio_system_update_boost_meter_sounds(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_update_boost_meter_sounds(c, arg(c, 0));
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0029_ab40,
    a_ssx_audio_system_update_boost_meter_sounds,
    "SSXAudioSystem_UpdateBoostMeterSounds",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    const OWNER_METER: u32 = 0x1b0;
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::vbase::VbPtr;

    /// This module's gate word and magic (`target/gate/native/n20/gates.tsv` row `soundsys_18`).
    const GATE: u32 = DATA + 0x23f0;
    const MAGIC: u32 = 0x5e20_0030;

    // Config / journals (DATA + 0x10000 .. 0x10500).
    const CFG: u32 = DATA + 0x10000;
    const CFG_REPLAY_V0: u32 = 0x00;
    const CFG_REPLAY_BUSY: u32 = 0x08;
    const CFG_GAIN_LO: u32 = 0x10;
    const CFG_GAIN_HI: u32 = 0x14;
    const CFG_GAIN_CALLS: u32 = 0x18;
    const CFG_ADD_TIMER_CALLS: u32 = 0x1c;
    const CFG_ADD_TIMER_LOG: u32 = 0x100;

    // Fixture objects (DATA + 0x28000 .. 0x32000).
    const SYS: u32 = DATA + 0x20000;
    const MONITOR: u32 = DATA + 0x28000;
    const OWNER_ALT: u32 = DATA + 0x29000;
    const RACE_MAN: u32 = DATA + 0x2a000;
    // Rider offsets the fixture writes raw (`Rider`: uber_timer, finish_time, metrix, view_index,
    // is_human, is_local).
    const RIDER_STEP: u32 = 0x2f0;
    const RIDER_SIGN: u32 = 0x470;
    const RIDER_OWNER: u32 = 0x790;
    const RIDER_PITCH_SLOT: u32 = 0x870;
    const RIDER_HUMAN: u32 = 0x874;
    const RIDER_LOCAL: u32 = 0x87c;
    const RIDER0: u32 = DATA + 0x2b000;
    const RIDER1: u32 = DATA + 0x2c000;
    const OWNER0: u32 = DATA + 0x2d000;
    const OWNER1: u32 = DATA + 0x2d400;
    const METER0: u32 = DATA + 0x2e000;
    const METER1: u32 = DATA + 0x2e800;
    const MODULE: u32 = DATA + 0x2f000;
    const ROOT_OBJ: u32 = DATA + 0x2f800;
    const T_RECORDS: u32 = DATA + 0x30000;
    const T34: u32 = DATA + 0x30200;
    const T38: u32 = DATA + 0x30240;
    const T60: u32 = DATA + 0x30300;
    const T64: u32 = DATA + 0x30320;
    const T68: u32 = DATA + 0x30340;
    const T6C: u32 = DATA + 0x30360;
    const T74: u32 = DATA + 0x30380;
    const T80: u32 = DATA + 0x303a0;
    const T84: u32 = DATA + 0x303c0;
    const T78: u32 = DATA + 0x303e0;
    const T7C: u32 = DATA + 0x30400;
    const T70: u32 = DATA + 0x30440;
    const PUSH_BANK: u32 = DATA + 0x30500;
    const PUSH_SAMPLE: u32 = DATA + 0x30520;
    const GAINS: u32 = DATA + 0x30540;
    const ALT_RECORDS: u32 = DATA + 0x30600;
    const ALT_T38: u32 = DATA + 0x30700;
    const ALT_GAINS: u32 = DATA + 0x30780;
    const REPLAY_PTR: u32 = DATA + 0x31000;
    const BE_PTR: u32 = DATA + 0x31100;

    const CLAMP_VALUES: [u32; 8] = [0xffff_fffb, 50, 127, 200, 0xffff_ffff, 0, 126, 0xffff_ff80];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn answer(c: &mut Cpu, v: u64) {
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
                    $(hook(
                        ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                        $name,
                        prev_cell($name),
                    );)*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_is_replay_playing s07 OVERRIDE_00288AE0 f_00288ae0__generated |c| {
            let v = c.bus.read64(CFG + CFG_REPLAY_V0);
            answer(c, v)
        };
        fake_be_get_be s01 OVERRIDE_0014DC80 f_0014dc80__generated |c| {
            answer(c, sx(BE_PTR))
        };
        fake_be_get_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| {
            answer(c, 0)
        };
        fake_get_race_man s07 OVERRIDE_0028B1D8 f_0028b1d8__generated |c| {
            answer(c, sx(RACE_MAN))
        };
        fake_get_game_module s07 OVERRIDE_0028B1C8 f_0028b1c8__generated |c| {
            answer(c, sx(MODULE))
        };
        fake_replay_busy s07 OVERRIDE_00270280 f_00270280__generated |c| {
            let v = c.bus.read64(CFG + CFG_REPLAY_BUSY);
            answer(c, v)
        };
        fake_get_channel_gain s07 OVERRIDE_00287968 f_00287968__generated |c| {
            let n = c.bus.read32(CFG + CFG_GAIN_CALLS);
            c.bus.write32(CFG + CFG_GAIN_CALLS, n.wrapping_add(1));
            let lo = c.bus.read32(CFG + CFG_GAIN_LO).wrapping_add(n.wrapping_mul(0x9e37_79b9));
            let hi = c.bus.read32(CFG + CFG_GAIN_HI);
            answer(c, ((hi as u64) << 32) | lo as u64)
        };
        fake_add_timer s08 OVERRIDE_002ADCA0 f_002adca0__generated |c| {
            let n = c.bus.read32(CFG + CFG_ADD_TIMER_CALLS);
            c.bus.write32(CFG + CFG_ADD_TIMER_CALLS, n.wrapping_add(1));
            if n < 16 {
                let base = CFG + CFG_ADD_TIMER_LOG + n * 64;
                for i in 0..8u32 {
                    c.bus.write64(base + 8 * i, c.g[A0 + i as usize][0]);
                }
            }
            answer(c, 0)
        };
        fake_memset s15 OVERRIDE_00416210 f_00416210__generated |c| {
            let dst = c.g[A0][0] as u32;
            let val = c.g[A1][0] as u8;
            let n = c.g[A2][0] as u32;
            for i in 0..n.min(64) {
                c.bus.write8(dst.wrapping_add(i), val);
            }
            answer(c, sx(dst))
        };
        fake_play_pushed s07 OVERRIDE_002906B8 f_002906b8__generated |c| {
            answer(c, 0)
        };
    }

    fn wire_owner(c: &mut Cpu, obj: u32, records: u32, t38: u32, gains: u32, count: u32) {
        let q = obj.wrapping_add(PUSH_QUEUE);
        put32(c, q.wrapping_add(QUEUE_RECORDS), records);
        put32(c, q.wrapping_add(QUEUE_TABLE_34), T34);
        put32(c, q.wrapping_add(QUEUE_TABLE_38), t38);
        put32(c, q.wrapping_add(QUEUE_TABLE_3C), gains);
        put32(c, q.wrapping_add(QUEUE_TABLE_60), T60);
        put32(c, q.wrapping_add(QUEUE_TABLE_64), T64);
        put32(c, q.wrapping_add(QUEUE_TABLE_68), T68);
        put32(c, q.wrapping_add(QUEUE_TABLE_6C), T6C);
        put32(c, q.wrapping_add(QUEUE_TABLE_70), T70);
        put32(c, q.wrapping_add(QUEUE_TABLE_74), T74);
        put32(c, q.wrapping_add(QUEUE_TABLE_78), T78);
        put32(c, q.wrapping_add(QUEUE_TABLE_7C), T7C);
        put32(c, q.wrapping_add(QUEUE_TABLE_80), T80);
        put32(c, q.wrapping_add(QUEUE_TABLE_84), T84);
        put32(c, obj.wrapping_add(PUSH_COUNT), count);
    }

    fn setup(c: &mut Cpu, r: &mut Rng, seed: u32) {
        arm(c);
        for i in 0..(0x500u32 / 4) {
            put32(c, CFG + 4 * i, 0);
        }
        fill(c, r, SYS, 0x120 / 4);
        fill(c, r, SYS.wrapping_add(SYS_LAST_LEVEL), 6);
        fill(c, r, MONITOR, 0x280 / 4);
        fill(c, r, OWNER_ALT, 0x400 / 4);
        fill(c, r, RACE_MAN, 0x40 / 4);
        fill(c, r, RIDER0, 0x880 / 4);
        fill(c, r, RIDER1, 0x880 / 4);
        fill(c, r, OWNER0, 0x200 / 4);
        fill(c, r, OWNER1, 0x200 / 4);
        fill(c, r, METER0, 0x3c0 / 4);
        fill(c, r, METER1, 0x3c0 / 4);
        fill(c, r, MODULE, 0x220 / 4);
        fill(c, r, T_RECORDS, 0x100 / 4);
        fill(c, r, T34, 0x20 / 4);
        fill(c, r, T38, 0x80 / 4);
        fill(c, r, T60, 0x20 / 4);
        fill(c, r, T64, 0x20 / 4);
        fill(c, r, T68, 0x20 / 4);
        fill(c, r, T6C, 0x20 / 4);
        fill(c, r, T70, 0x60 / 4);
        fill(c, r, T74, 0x20 / 4);
        fill(c, r, T78, 0x20 / 4);
        fill(c, r, T7C, 0x20 / 4);
        fill(c, r, T80, 0x20 / 4);
        fill(c, r, T84, 0x20 / 4);
        fill(c, r, PUSH_BANK, 0x20 / 4);
        fill(c, r, PUSH_SAMPLE, 0x20 / 4);
        fill(c, r, GAINS, 0x20 / 4);
        fill(c, r, ALT_RECORDS, 0x100 / 4);
        fill(c, r, ALT_T38, 0x80 / 4);
        fill(c, r, ALT_GAINS, 0x20 / 4);

        put32(c, SYS.wrapping_add(SYS_MONITOR), MONITOR);
        put32(c, SYS.wrapping_add(SYS_PUSH_BANK), PUSH_BANK);
        put32(c, SYS.wrapping_add(SYS_PUSH_SAMPLE), PUSH_SAMPLE);
        put32(c, SYS.wrapping_add(SYS_SND_ROOT), ROOT_OBJ);

        let alias_seed = seed % 9 == 8;
        let alt_seed = seed % 7 == 0;
        let owner = if alias_seed || alt_seed {
            OWNER_ALT
        } else {
            MONITOR
        };
        put32(c, ROOT_OBJ, owner);
        wire_owner(
            c,
            MONITOR,
            T_RECORDS,
            T38,
            GAINS,
            if seed % 2 == 0 { 0 } else { 1 },
        );
        wire_owner(
            c,
            OWNER_ALT,
            ALT_RECORDS,
            ALT_T38,
            ALT_GAINS,
            if seed % 2 == 0 { 1 } else { 0 },
        );
        if alias_seed {
            // The queue table-0x38 pointer aliases the monitor push count: the 0x7f write
            // overwrites the count word (0 -> 127), so the clamp reads the table at index 127.
            put32(c, OWNER_ALT.wrapping_add(PUSH_COUNT), 0);
            put32(
                c,
                OWNER_ALT
                    .wrapping_add(PUSH_QUEUE)
                    .wrapping_add(QUEUE_TABLE_38),
                OWNER_ALT.wrapping_add(PUSH_COUNT),
            );
            let val = match (seed % 5) % 3 {
                0 => (-5i32) as u32,
                1 => 50,
                _ => 200,
            };
            put32(c, OWNER_ALT.wrapping_add(0x3f0), val);
        }
        for (i, v) in CLAMP_VALUES.iter().enumerate() {
            put32(c, T38.wrapping_add(4 * i as u32), *v);
            put32(c, ALT_T38.wrapping_add(4 * i as u32), *v);
        }

        put32(c, RACE_MAN.wrapping_add(RACE_MAN_RIDERS), RIDER0);
        put32(c, RACE_MAN.wrapping_add(RACE_MAN_RIDERS + 4), RIDER1);
        put32(c, MODULE.wrapping_add(MODULE_REPLAY), REPLAY_PTR);
        put32(
            c,
            MODULE.wrapping_add(MODULE_STATE),
            if seed % 11 == 4 { 3 } else { 4 },
        );
        let mode = match seed % 4 {
            0 => 2u8,
            1 => 1,
            2 => 0,
            _ => 0x82,
        };
        c.bus.write8(PLAYER_MODE, mode);
        let key = ((0x2000_0000u64 + seed as u64) << 32) | (0x1234_5678u64 ^ seed as u64);
        c.bus.write64(TIMER_KEY_ADDR, key);
        let flags = match seed % 7 {
            0 => 1u32,
            1 => 3,
            2 => 2,
            3 => 4,
            4 => 6,
            5 => 0xffff_fffe,
            _ => 0,
        };
        put32(c, GAME_GP.wrapping_sub(GP_RACE_FLAGS), flags);

        let replay_v0 = match seed % 23 {
            0 => 1u64,
            1 => 1u64 << 32,
            2 => u64::MAX,
            _ => 0,
        };
        c.bus.write64(CFG + CFG_REPLAY_V0, replay_v0);
        let busy = match seed % 13 {
            0 => 1u64,
            1 => 1u64 << 32,
            2 => 0xdead_beef_0000_0001u64,
            _ => 0,
        };
        c.bus.write64(CFG + CFG_REPLAY_BUSY, busy);
        put32(c, CFG + CFG_GAIN_HI, 0x9e37_0000 | (seed & 0xffff));
        put32(c, CFG + CFG_GAIN_LO, r.next_u32());

        for i in 0..2u32 {
            let rider = if i == 0 { RIDER0 } else { RIDER1 };
            let rider_owner = if i == 0 { OWNER0 } else { OWNER1 };
            let meter = if i == 0 { METER0 } else { METER1 };
            let k = seed.wrapping_add(7 * i);
            let human = if k % 8 == 0 { 0 } else { 1 + r.next_u32() };
            put32(c, rider.wrapping_add(RIDER_HUMAN), human);
            let local = if k % 8 == 1 {
                0
            } else {
                match (k / 8) % 4 {
                    0 => 0x8000_0000,
                    1 => r.next_u32() | 1,
                    2 => 1,
                    _ => r.next_u32(),
                }
            };
            put32(c, rider.wrapping_add(RIDER_LOCAL), local);
            put32(c, rider.wrapping_add(RIDER_OWNER), rider_owner);
            let meter_null = (seed / 3 + i) % 23 == 7;
            if meter_null {
                put32(c, rider_owner.wrapping_add(OWNER_METER), 0);
            } else {
                put32(c, rider_owner.wrapping_add(OWNER_METER), meter);
                let lc = (seed / 3 + i) % 12;
                let (max, cur, last_level) = match lc {
                    0 => (1.0f32, 0.8f32, 0i32),
                    1 => (1.0, 0.85, 8),
                    2 => (1.0, -0.17, -5),
                    3 => (1.0, 0.0, -1),
                    4 => (1.0, 1.0, 10),
                    5 => (1.0, 1.5, 14),
                    6 => (0.5, 0.5, 10),
                    7 => (2.0, 1.0, 4),
                    8 => (1.0, -0.05, 0),
                    9 => (1.0, 0.31, 2),
                    10 => (0.0, 1.0, 0),
                    _ => (0.5, 0.85, 7),
                };
                put32(c, meter.wrapping_add(METER_VALUES + 4), max.to_bits());
                put32(c, meter.wrapping_add(METER_VALUES + 8), cur.to_bits());
                put32(
                    c,
                    SYS.wrapping_add(SYS_LAST_LEVEL + 4 * i),
                    last_level as u32,
                );
            }
            put32(c, rider.wrapping_add(RIDER_PITCH_SLOT), (seed / 31 + i) % 2);
            let sc = (seed / 5 + 3 * i) % 17;
            let (step, last_step) = match sc {
                0 => (-0.375f32, 5u32),
                1 => (0.0f32, 0),
                2 => (0.625f32, 2),
                3 => (1.125f32, 3),
                4 => (1.625f32, 4),
                5 => (2.125f32, 5),
                6 => (2.625f32, 6),
                7 => (3.125f32, 7),
                8 => (3.625f32, 8),
                9 => (4.125f32, 9),
                10 => (4.625f32, 10),
                11 => (5.125f32, 11),
                12 => (5.625f32, 12),
                13 => (6.125f32, 13),
                14 => (6.625f32, 14),
                15 => (1.125f32, 7),
                _ => (3.125f32, 6),
            };
            put32(c, rider.wrapping_add(RIDER_STEP), step.to_bits());
            put32(c, SYS.wrapping_add(SYS_LAST_STEP + 4 * i), last_step);
            let sig = (seed / 17 + 5 * i) % 5;
            let sign = match sig {
                0 => 0.5f32,
                1 => -1.5f32,
                2 => 0.0f32,
                3 => -0.0f32,
                _ => -0.25f32,
            };
            put32(c, rider.wrapping_add(RIDER_SIGN), sign.to_bits());
        }
        c.g[A0][0] = sx(SYS);
        c.g[A1][0] = 0;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
    }

    // Branches: replay playing (low-word-only and high-word-only nonzero) early return; mode
    // byte 2/1/0/0x82 (two vs one rider slot); each slot human/local skip combinations
    // (negative local word counted nonzero); missing meter pointer; level floor adjust (negative
    // fractions, exact, zero max) and rise above zero vs not rising vs level <= 0;
    // GetChannelGainPtr + BankMonitor_AddTimer (whole register journal) + pitch bump; step floor
    // <= 0 / mismatch / >= 13 / odd 5..11 skipped / candidate cases; sign >= 0 (0, -0.0, positive)
    // vs negative; race flag bit set/clear; replay-busy zero/one/high-word-only; module state 4
    // or 3; the push-and-play path with monitor count 0/1, template copy, table stores, memset,
    // push bank/sample, distinct/alias owner queue with the clamp result 0/50/200 (0x7f), both
    // gain calls and Audio_PlayPushedSound.
    #[test]
    fn ssx_audio_system_update_boost_meter_sounds_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_0029ab40__generated,
            a_ssx_audio_system_update_boost_meter_sounds,
            420,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0029_ab40, 0);
                c.pc = 0x0029_ab40;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                setup(c, &mut r, seed);
                // The three virtual-base words, adopted (stale blocks) on about half the seeds.
                if seed.wrapping_mul(0x9e37_79b9) >> 31 == 1 {
                    for at in [SYS + SYS_MONITOR, SYS + SYS_SND_ROOT, ROOT_OBJ] {
                        crate::difftest::adopt_stale::<VbPtr>(c, at);
                    }
                }
            },
        );
    }
}
