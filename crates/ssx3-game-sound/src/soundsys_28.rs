//! `soundsys_28` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-soundsys-28`):
//! `SSXAudioSystem_StopTrackedSounds`, `SSXAudioSystem_OnBoostMeterMessage` and
//! `SSXAudioSystem_PlayMeterFullSound`.
//!
//! The audio system, its bank-monitor queues, the play-history ring and the riders stay in guest
//! RAM at their addresses and layouts where register-level code still reads them, through the
//! named offsets below. Every callee stays a call by address (`call_ret` / `call_words8`) so the
//! call logs match the generated bodies; the whole 64-bit timer callback words are read from
//! their `.rodata` addresses and forwarded in all eight argument lanes where the old bodies do.
//!
//! Floats: the `0.0f <= rider->mFinishTime` guard is the PS2 total-order comparison
//! (`FpuF32::le`). The play-history ring keeps the old body's exact pop/push read and store order,
//! including the full/empty checks and 32-bit wrap, because its fields can alias the ring buffer.
//! The inlined voice push of `PlayMeterFullSound` keeps the queue table writes, the alias-sensitive
//! owner-table clamp sequence and the `memset` call.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and register saves, `f0`/`f1`/fcc
//! residue, stale argument lanes a callee does not read, and the `v0` leftovers of the void
//! functions. Kernel services: none (the sound lock and audio work are guest calls).

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{
    BANK_MONITOR, SsxAudio, audio_vbase, read_audio, read_audio_base, with_audio,
};
use ssx3_game_base::race::{GameModule, read_rider};
use ssx3_game_base::vbase::vbase;

use crate::soundsys_10::{bm, bm_mut, set_position};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const IS_REPLAY_PLAYING: u32 = 0x0028_8ae0;
const GET_CHANNEL_GAIN: u32 = 0x0028_7968;
const BANK_MONITOR_ADD_TIMER: u32 = 0x002a_dca0;
const BANK_MONITOR_KILL_TIMERS: u32 = 0x002a_dde0;
const BANK_MONITOR_STOP_HANDLE: u32 = 0x002a_d5f0;
const GET_GAME_MODULE: u32 = 0x0028_b1c8;
const REPLAY_BUSY: u32 = 0x0027_0280;
const MEMSET: u32 = 0x0041_6210;
const PLAY_PUSHED: u32 = 0x0029_06b8;
const ARCADE_SAY: u32 = 0x002a_3c00;

// --- Guest data. -------------------------------------------------------------------------------

/// `SSXAudioSystem`: the bank manager's virtual-base word (`cBankSys::_vb$12cBankManager`, `+0`),
/// the push bank/sample tables (`+4`/`+8`), the stream system's virtual-base word
/// (`cMusicSys::_vb$10cStreamSys`, `+0x118`, whose own first word names the bank manager), the
/// turbo timer reference (`+0x59e4`) and the play-history ring at `+0x597c` (capacity, array,
/// head, tail). The virtual-base words are read with `audio_vbase`/`vbase`.
#[cfg(test)]
const AUDIO_MONITOR: u32 = SsxAudio::BANK_SYS_VBASE;
#[cfg(test)]
const AUDIO_PUSH_BANK: u32 = 0x4;
#[cfg(test)]
const AUDIO_PUSH_SAMPLE: u32 = 0x8;
#[cfg(test)]
const AUDIO_SND_ROOT: u32 = SsxAudio::MUSIC_SYS_VBASE;
#[cfg(test)]
const AUDIO_TURBO_REF: u32 = 0x59e4;
#[cfg(test)]
const RING_SIZE: u32 = 0x597c;
#[cfg(test)]
const RING_ARRAY: u32 = 0x5980;
#[cfg(test)]
const RING_HEAD: u32 = 0x5984;
#[cfg(test)]
const RING_TAIL: u32 = 0x5988;
const AUDIO_MONITOR_OFFSET: u32 = 0x1d8;

/// `cPauseState_Flags`, addressed relative to `gp`.
const GP_RACE_FLAGS: u32 = 0x6a0;

/// The monitor's inline push queue (`monitor + 0x1d8`): the 24-byte record template (`+0x1dc`,
/// `+0x1e4`, `+0x1ec`), the push count (`+0x1f4`), the inline handle array (`+0x1fc`), the
/// per-entry tables (`+0x20` records and `+0x34`..`+0x84`) and the queue's records/gains.
const PUSH_QUEUE: u32 = 0x1d8;
#[cfg(test)]
const PUSH_COUNT: u32 = 0x1f4;
const TEMPLATE0: u32 = 0x1dc;
const TEMPLATE1: u32 = 0x1e4;
const TEMPLATE2: u32 = 0x1ec;
#[cfg(test)]
const QUEUE_RECORDS: u32 = 0x20;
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
#[cfg(test)]
const OWNER_GAINS: u32 = 0x214;
const RECORD_SIZE: u32 = 0x18;

/// The 64-bit callback keys in `.rodata`: the 2D chime callback and the turbo-use callback.
const TIMER_KEY_BOOST_2D: u32 = 0x004a_3678;
const TIMER_KEY_TURBO_USE: u32 = 0x004a_36a8;

// --- Helpers. ----------------------------------------------------------------------------------

/// The tracked-sound ring's capacity (`play_history.array_size`).
fn ring_size(c: &mut Cpu, this: u32) -> u32 {
    read_audio(c, this, |a| a.play_history.array_size as u32)
}

/// The ring's data pointer (`play_history.array`).
fn ring_array(c: &mut Cpu, this: u32) -> u32 {
    read_audio(c, this, |a| a.play_history.array)
}

/// The ring's push index (`play_history.head`).
fn ring_head(c: &mut Cpu, this: u32) -> u32 {
    read_audio(c, this, |a| a.play_history.head as u32)
}

/// The ring's pop index (`play_history.tail`).
fn ring_tail(c: &mut Cpu, this: u32) -> u32 {
    read_audio(c, this, |a| a.play_history.tail as u32)
}

/// A word of the audio system around the play-option queue at `queue` (`monitor + 0x1d8`).
fn qd<T>(c: &mut Cpu, queue: u32, f: impl FnOnce(&SsxAudio) -> T) -> T {
    read_audio_base(c, queue, BANK_MONITOR, f)
}

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Call `target` with `a0`..`a3` set from `args` (unlisted lanes zeroed) and return the whole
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

/// The HI word of the PS2 signed `div` (remainder); Cpu::div's divide-by-zero answer is the
/// numerator and its `MIN / -1` remainder is zero.
fn div_rem(n: i32, d: i32) -> i32 {
    if d == 0 {
        n
    } else if n == i32::MIN && d == -1 {
        0
    } else {
        n % d
    }
}

/// One ring pop: the old body reads the tail word for the array index, checks the incremented
/// tail against the capacity (wrapping to 0) and returns the loaded word.
fn ring_pop(c: &mut Cpu, this: u32, tail_word: u32, next_tail: u32) -> u32 {
    let array = ring_array(c, this);
    let addr = array.wrapping_add(tail_word.wrapping_shl(2));
    let size = ring_size(c, this);
    let value = rd32(c, addr);
    let less = (sx(next_tail) as i64) < (sx(size) as i64);
    with_audio(c, this, |a| {
        a.play_history.tail = if less { next_tail as i32 } else { 0 };
    });
    value
}

/// One ring push: compute `(head + 1) % size` and skip when it equals the tail (full); otherwise
/// store the word at `array[head]` and advance/wrap the head, then return the fresh head.
fn ring_push(c: &mut Cpu, this: u32, head: u32, value: u32) -> u32 {
    let size = ring_size(c, this);
    let next = head.wrapping_add(1);
    let rem = div_rem(next as i32, size as i32) as u32;
    let tail = ring_tail(c, this);
    if rem == tail {
        ring_head(c, this)
    } else {
        let head_store = ring_head(c, this);
        let array = ring_array(c, this);
        let addr = array.wrapping_add(head_store.wrapping_shl(2));
        c.sw(addr, value as u64);
        let head2 = ring_head(c, this);
        let size2 = ring_size(c, this);
        let head_next = head2.wrapping_add(1);
        let less = (sx(head_next) as i64) < (sx(size2) as i64);
        with_audio(c, this, |a| {
            a.play_history.head = if less { head_next as i32 } else { 0 };
        });
        ring_head(c, this)
    }
}

/// One push-queue table store: `table[cursor] = value` with `shift`/`extra`, re-reading the
/// monitor's cursor and the queue's table pointer (`field`) each time.
fn store_entry(
    c: &mut Cpu,
    monitor: u32,
    field: fn(&SsxAudio) -> u32,
    shift: u32,
    extra: u32,
    value: u32,
) {
    let cursor = bm(c, monitor, |a| a.opts_inst as u32);
    let base = bm(c, monitor, field);
    let at = base
        .wrapping_add(cursor.wrapping_shl(shift))
        .wrapping_add(extra);
    wr32(c, at, value);
}

/// The owner-queue clamp fallback: re-read the count/table and return either the unsigned byte
/// there (when the signed word is below 127) or 127.
fn clamp_high(c: &mut Cpu, queue: u32, vals: u32) -> u32 {
    let at = vals.wrapping_add(qd(c, queue, |a| a.opts_inst as u32).wrapping_shl(2));
    if (c.lw(at) as i64) < 127 {
        let at = vals.wrapping_add(qd(c, queue, |a| a.opts_inst as u32).wrapping_shl(2));
        c.lbu(at) as u32
    } else {
        0x7f
    }
}

// --- SSXAudioSystem_StopTrackedSounds (0x295cc8). ----------------------------------------------

/// `void SSXAudioSystem_StopTrackedSounds(SSXAudioSystem* audio, int event)` (0x295cc8): walk the
/// play-history ring (`audio+0x597c`: capacity, array, head, tail); each iteration pops five
/// words (event, handle, time, looping, hull). A matching event drops the record and, when the
/// looping word is nonzero, stops its handle through the monitor's `BANKMONITOR_StopHandle`
/// (`handle`, type 1, fade 0.0f); a different event pushes all five words back.
pub fn ssx_audio_system_stop_tracked_sounds(c: &mut Cpu, this: u32, event: u64) -> R<()> {
    let head0 = ring_head(c, this);
    let tail0 = ring_tail(c, this);
    let size0 = ring_size(c, this);
    let num = head0.wrapping_sub(tail0).wrapping_add(size0);
    let rem = div_rem(num as i32, size0 as i32);
    let mut count = rem as i64;
    if count <= 0 {
        return Ok(());
    }
    let mut loop_head = ring_head(c, this);
    loop {
        let tail_first = ring_tail(c, this);
        let head_a = loop_head;
        let event_id;
        let mut a0;
        let mut a1;
        if head_a != tail_first {
            let tail_word = ring_tail(c, this);
            event_id = ring_pop(c, this, tail_word, tail_first.wrapping_add(1));
            a0 = ring_head(c, this);
            a1 = ring_tail(c, this);
        } else {
            event_id = u32::MAX;
            a0 = head_a;
            a1 = tail_first;
        }
        let second;
        if a0 != a1 {
            let tail_word = ring_tail(c, this);
            second = ring_pop(c, this, tail_word, a1.wrapping_add(1));
            a0 = ring_head(c, this);
            a1 = ring_tail(c, this);
        } else {
            second = u32::MAX;
        }
        let third;
        if a0 != a1 {
            let tail_word = ring_tail(c, this);
            third = ring_pop(c, this, tail_word, a1.wrapping_add(1));
            a0 = ring_head(c, this);
            a1 = ring_tail(c, this);
        } else {
            third = u32::MAX;
        }
        let fourth;
        if a0 != a1 {
            let tail_word = ring_tail(c, this);
            fourth = ring_pop(c, this, tail_word, a1.wrapping_add(1));
            a0 = ring_head(c, this);
            a1 = ring_tail(c, this);
        } else {
            fourth = u32::MAX;
        }

        let fifth = if a0 != a1 {
            let tail_word = ring_tail(c, this);
            ring_pop(c, this, tail_word, a1.wrapping_add(1))
        } else {
            u32::MAX
        };
        if event == sx(event_id) {
            if fourth != 0 {
                let root = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
                c.f[12] = 0;
                let monitor = sx(vbase(c, root).wrapping_add(AUDIO_MONITOR_OFFSET));
                let _ = call_ret(
                    c,
                    BANK_MONITOR_STOP_HANDLE,
                    &[monitor, sx(second), 1, sx(second)],
                )?;
            }
        } else {
            let mut head = ring_head(c, this);
            head = ring_push(c, this, head, event_id);
            head = ring_push(c, this, head, second);
            head = ring_push(c, this, head, third);
            head = ring_push(c, this, head, fourth);
            let _ = ring_push(c, this, head, fifth);
        }
        count = sx((count as u32).wrapping_sub(1)) as i64;
        if count != 0 {
            loop_head = ring_head(c, this);
        } else {
            break;
        }
    }
    Ok(())
}

// --- SSXAudioSystem_OnBoostMeterMessage (0x299638). --------------------------------------------

/// `void SSXAudioSystem_OnBoostMeterMessage(SSXAudioSystem* audio, cRider* rider)` (0x299638):
/// for a local human rider still before the finish line, create the 400 ms 2D chime monitor on
/// the sound's monitor queue, play the DJ arcade line for the rider's uber level (`0x10` at 10,
/// `8` at 5..9, else `4`), kill the old turbo-use timers and, with no turbo reference, create the
/// 3000 ms turbo-use monitor.
pub fn ssxaudio_on_boost_meter_message(c: &mut Cpu, this: u32, obj: u32) -> R<()> {
    if call_ret(c, IS_REPLAY_PLAYING, &[sx(this)])? != 0 {
        return Ok(());
    }
    if read_rider(c, obj, |r| r.is_human) == 0 {
        return Ok(());
    }
    if read_rider(c, obj, |r| r.is_local) == 0 {
        return Ok(());
    }
    let finish = FpuF32(read_rider(c, obj, |r| r.finish_time.to_bits()));
    if FpuF32::ZERO.le(finish) {
        return Ok(());
    }
    let root = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
    let owner = vbase(c, root);
    let monitor = sx(owner.wrapping_add(AUDIO_MONITOR_OFFSET));
    let gain = call_ret(c, GET_CHANNEL_GAIN, &[sx(this), 9, 0])?;
    let key1 = Addr(TIMER_KEY_BOOST_2D).read_u64_unaligned(c);
    call_words8(
        c,
        BANK_MONITOR_ADD_TIMER,
        [monitor, 0x190, key1, gain, 0, 0x6b, 0x7f, 0],
    )?;
    let level = read_rider(c, obj, |r| r.uber_level) as u32;
    if level == 10 {
        let _ = call_ret(c, ARCADE_SAY, &[sx(this), sx(obj), 0x10])?;
    } else if (sx(level) as i64) < 5 {
        let _ = call_ret(c, ARCADE_SAY, &[sx(this), sx(obj), 4])?;
    } else {
        let _ = call_ret(c, ARCADE_SAY, &[sx(this), sx(obj), 8])?;
    }
    let root = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
    let key2 = Addr(TIMER_KEY_TURBO_USE).read_u64_unaligned(c);
    let owner = vbase(c, root);
    let monitor = sx(owner.wrapping_add(AUDIO_MONITOR_OFFSET));
    call_words8(
        c,
        BANK_MONITOR_KILL_TIMERS,
        [monitor, key2, 0, 0, 0, 0, 0, 0],
    )?;
    if read_audio(c, this, |a| a.turbo_ref) != 0 {
        return Ok(());
    }
    let root = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
    let owner = vbase(c, root);
    let monitor = sx(owner.wrapping_add(AUDIO_MONITOR_OFFSET));
    call_words8(
        c,
        BANK_MONITOR_ADD_TIMER,
        [monitor, 0xbb8, key2, sx(obj), 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- SSXAudioSystem_PlayMeterFullSound (0x2997b8). ---------------------------------------------

/// `void SSXAudioSystem_PlayMeterFullSound(SSXAudioSystem* audio, cRider* rider)` (0x2997b8):
/// when the rider is local and human, before the finish line, not paused or replay-busy and the
/// game-flow state is still `kGFSM_Riding` (4), push and play the full-meter sound (push record
/// on the monitor queue, per-entry tables, bank 0 / patch 105, clamp from the owner queue and
/// the channel gain pointer).
pub fn ssx_audio_system_play_meter_full_sound(c: &mut Cpu, this: u32, obj: u32) -> R<()> {
    if call_ret(c, IS_REPLAY_PLAYING, &[sx(this)])? != 0 {
        return Ok(());
    }
    if read_rider(c, obj, |r| r.is_human) == 0 {
        return Ok(());
    }
    if read_rider(c, obj, |r| r.is_local) == 0 {
        return Ok(());
    }
    let finish = FpuF32(read_rider(c, obj, |r| r.finish_time.to_bits()));
    let mut play = 1u32;
    if FpuF32::ZERO.le(finish) {
        play = 0;
    }
    let gp = c.g[GP][0] as u32;
    let flags = rd32(c, gp.wrapping_sub(GP_RACE_FLAGS)) & 1;
    if flags != 0 {
        play = 0;
    } else {
        let module = call_ret(c, GET_GAME_MODULE, &[])? as u32;
        let replay = c.read_object::<GameModule, _>(module, |g| g.replay);
        let busy = call_ret(c, REPLAY_BUSY, &[sx(replay)])?;
        if busy != 0 {
            play = 0;
        }
    }
    let module = call_ret(c, GET_GAME_MODULE, &[])? as u32;
    let state = c.read_object::<GameModule, _>(module, |g| g.current_state_id);
    if state != 4 {
        play = 0;
    }
    if play == 0 {
        return Ok(());
    }

    // The inlined voice push on the monitor's own queue.
    let monitor = audio_vbase(c, this, SsxAudio::BANK_SYS_VBASE);
    let queue = monitor.wrapping_add(PUSH_QUEUE);
    let count_inc = bm(c, monitor, |a| a.opts_inst as u32).wrapping_add(1);
    bm_mut(c, monitor, |a| a.opts_inst = count_inc as i32);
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
    store_entry(c, monitor, |a| a.opts_pos_static, 2, 0, 0);
    let count = bm(c, monitor, |a| a.opts_inst as u32);
    let records = bm(c, monitor, |a| a.opts_current);
    let record = records.wrapping_add(count.wrapping_mul(RECORD_SIZE));
    let table38 = bm(c, monitor, |a| a.opts_base_vol);
    let dst38 = table38.wrapping_add(count.wrapping_shl(2));
    let first = c.lb(record) as u32;
    wr32(c, dst38, first);
    store_entry(c, monitor, |a| a.opts_vol_control, 2, 0, 0);
    let count = bm(c, monitor, |a| a.opts_inst as u32);
    let slots = queue
        .wrapping_add(count.wrapping_shl(3))
        .wrapping_add(QUEUE_SLOTS);
    let _ = c.lend_at(&[slots], |c| call_ret(c, MEMSET, &[sx(slots), 0, 8]))?;
    store_entry(c, monitor, |a| a.opts_ptr, 2, 0, 0);
    store_entry(c, monitor, |a| a.opts_viewport, 2, 0, 0);
    store_entry(c, monitor, |a| a.opts_vanish, 2, 0, 0);
    store_entry(c, monitor, |a| a.opts_radius, 2, 0, 0);
    store_entry(c, monitor, |a| a.opts_delay, 4, 4, 0);
    store_entry(c, monitor, |a| a.opts_delay, 4, 0, 0x64);
    store_entry(c, monitor, |a| a.opts_delay, 4, 8, 0x5a);
    store_entry(c, monitor, |a| a.opts_delay, 4, 0xc, 0x32);
    store_entry(c, monitor, |a| a.opts_external_vol, 2, 0, 0);
    store_entry(c, monitor, |a| a.opts_two_player_pan, 2, 0, 0);
    store_entry(c, monitor, |a| a.opts_two_player_side, 2, 0, 0);
    store_entry(c, monitor, |a| a.opts_map_to_max_vol, 2, 0, 0x7f);
    store_entry(c, monitor, |a| a.opts_close_on_end, 2, 0, 1);
    let monitor = audio_vbase(c, this, SsxAudio::BANK_SYS_VBASE);
    let bank_table = read_audio(c, this, |a| a.bank_sys_bank);
    let count = bm(c, monitor, |a| a.opts_inst as u32);
    wr32(c, bank_table.wrapping_add(count.wrapping_shl(2)), 0);
    let monitor = audio_vbase(c, this, SsxAudio::BANK_SYS_VBASE);
    let sample_table = read_audio(c, this, |a| a.bank_sys_patch);
    let count = bm(c, monitor, |a| a.opts_inst as u32);
    wr32(c, sample_table.wrapping_add(count.wrapping_shl(2)), 0x69);

    // The owner queue's clamp and the channel gain pointer.
    let root = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
    let owner = vbase(c, root);
    let owner_queue = owner.wrapping_add(PUSH_QUEUE);
    let count = bm(c, owner, |a| a.opts_inst as u32);
    let vals = bm(c, owner, |a| a.opts_base_vol);
    wr32(c, vals.wrapping_add(count.wrapping_shl(2)), 0x7f);
    let count = bm(c, owner, |a| a.opts_inst as u32);
    let idx = qd(c, owner_queue, |a| a.opts_inst as u32);
    let vals = bm(c, owner, |a| a.opts_base_vol);
    let records = bm(c, owner, |a| a.opts_current);
    let record = records.wrapping_add(count.wrapping_mul(RECORD_SIZE));
    let at = vals.wrapping_add(idx.wrapping_shl(2));
    let v = c.lw(at) as i64;
    let result: u32;
    if v < 127 {
        let at = vals.wrapping_add(qd(c, owner_queue, |a| a.opts_inst as u32).wrapping_shl(2));
        let v2 = c.lw(at) as i64;
        if v2 < 0 {
            result = 0;
        } else {
            result = clamp_high(c, owner_queue, vals);
        }
    } else {
        result = clamp_high(c, owner_queue, vals);
    }
    c.sb(record, result as u64);

    let root_ptr = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
    let gain = call_ret(c, GET_CHANNEL_GAIN, &[sx(this), 9, 0])?;
    let owner = vbase(c, root_ptr);
    let count = bm(c, owner, |a| a.opts_inst as u32);
    let gains = bm(c, owner, |a| a.opts_vol_control);
    wr32(c, gains.wrapping_add(count.wrapping_shl(2)), gain as u32);
    let _ = call_ret(c, PLAY_PUSHED, &[sx(this), sx(owner), sx(gains)])?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ssx_audio_system_stop_tracked_sounds(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_stop_tracked_sounds(c, arg(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_ssxaudio_on_boost_meter_message(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssxaudio_on_boost_meter_message(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_ssx_audio_system_play_meter_full_sound(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_play_meter_full_sound(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0029_5cc8,
        a_ssx_audio_system_stop_tracked_sounds,
        "SSXAudioSystem_StopTrackedSounds",
    ),
    (
        0x0029_9638,
        a_ssxaudio_on_boost_meter_message,
        "SSXAudioSystem_OnBoostMeterMessage",
    ),
    (
        0x0029_97b8,
        a_ssx_audio_system_play_meter_full_sound,
        "SSXAudioSystem_PlayMeterFullSound",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::hold_live;
    use crate::difftest::{DATA, GAME_GP, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::race::{Rider, with_rider};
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

    // The offsets of typed fields, to fill the block.
    const RIDER_FINISH_TIME: u32 = 0x470;
    const RIDER_UBER_LEVEL: u32 = 0x2f4;
    const RIDER_HUMAN: u32 = 0x874;
    const RIDER_LOCAL: u32 = 0x87c;

    // `GameModule`: the replay pointer and the current game-flow state.
    const MODULE_REPLAY: u32 = 0x28;
    const MODULE_STATE: u32 = 0x214;

    const GATE: u32 = DATA + 0x2490;
    const MAGIC: u32 = 0x5e20_003a;

    const CFG: u32 = DATA + 0x10000;
    const CFG_REPLAY_V0: u32 = 0x00;
    const CFG_GAIN: u32 = 0x08;
    const CFG_BUSY: u32 = 0x10;
    const CFG_MODULE: u32 = 0x18;
    const CFG_SAY_MUTATE: u32 = 0x20;
    const CFG_NEW_ROOT: u32 = 0x24;
    const CFG_SELF: u32 = 0x28;
    const CFG_KILL_MUTATE: u32 = 0x2c;
    const CFG_REF_AFTER: u32 = 0x30;
    const CFG_ADD_CALLS: u32 = 0x34;
    /// Whether adding a timer changes the rider's level, and to what.
    const CFG_TIMER_MUTATE: u32 = 0x38;
    const CFG_LEVEL_AFTER: u32 = 0x3c;
    const CFG_ADD_LOG: u32 = 0x40;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn reset_cfg(c: &mut Cpu) {
        for i in 0..(0x500u32 / 4) {
            put32(c, CFG + 4 * i, 0);
        }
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
                $(
                    hook(
                        ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                        $name,
                        prev_cell($name),
                    );
                )*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_replay s07 OVERRIDE_00288AE0 f_00288ae0__generated |c| {
            let v = c.bus.read64(CFG + CFG_REPLAY_V0);
            answer(c, v)
        };
        fake_gain s07 OVERRIDE_00287968 f_00287968__generated |c| {
            let v = c.bus.read64(CFG + CFG_GAIN);
            answer(c, v)
        };
        fake_add_timer s08 OVERRIDE_002ADCA0 f_002adca0__generated |c| {
            let n = c.bus.read32(CFG + CFG_ADD_CALLS);
            c.bus.write32(CFG + CFG_ADD_CALLS, n.wrapping_add(1));
            if n < 16 {
                let base = CFG + CFG_ADD_LOG + n * 64;
                for i in 0..8u32 {
                    c.bus.write64(base + 8 * i, c.g[A0 + i as usize][0]);
                }
            }
            if c.bus.read32(CFG + CFG_TIMER_MUTATE) != 0 {
                let level = c.bus.read32(CFG + CFG_LEVEL_AFTER);
                with_rider(c, OBJ2, |r| r.uber_level = level as i32);
            }
            answer(c, 0)
        };
        fake_arcade_say s08 OVERRIDE_002A3C00 f_002a3c00__generated |c| {
            if c.bus.read32(CFG + CFG_SAY_MUTATE) != 0 {
                let this = c.g[A0][0] as u32;
                let new_root = c.bus.read32(CFG + CFG_NEW_ROOT);
                crate::difftest::store32(c, this.wrapping_add(AUDIO_SND_ROOT), new_root);
            }
            answer(c, 0)
        };
        fake_kill_timers s08 OVERRIDE_002ADDE0 f_002adde0__generated |c| {
            if c.bus.read32(CFG + CFG_KILL_MUTATE) != 0 {
                let this = c.bus.read32(CFG + CFG_SELF);
                let refv = c.bus.read32(CFG + CFG_REF_AFTER);
                c.bus.write32(this.wrapping_add(AUDIO_TURBO_REF), refv);
            }
            answer(c, 0)
        };
        fake_stop_handle s08 OVERRIDE_002AD5F0 f_002ad5f0__generated |c| answer(c, 0);
        fake_get_game s07 OVERRIDE_0028B1C8 f_0028b1c8__generated |c| {
            let v = c.bus.read32(CFG + CFG_MODULE);
            answer(c, sx(v))
        };
        fake_replay_busy s07 OVERRIDE_00270280 f_00270280__generated |c| {
            let v = c.bus.read64(CFG + CFG_BUSY);
            answer(c, v)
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
        fake_play_pushed s07 OVERRIDE_002906B8 f_002906b8__generated |c| answer(c, 0);
    }

    // --- SSXAudioSystem_StopTrackedSounds. -----------------------------------------------------

    const SELF1: u32 = DATA + 0x20000;
    const ROOT1: u32 = DATA + 0x27000;
    const OWNER1: u32 = DATA + 0x28000;
    const ARRAY1: u32 = DATA + 0x30000;

    fn setup_f1(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0029_5cc8, 0);
        c.pc = 0x0029_5cc8;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        arm(c);
        reset_cfg(c);
        fill(c, &mut r, ARRAY1, 0x200 / 4);
        put32(c, ROOT1, OWNER1);
        put32(c, SELF1.wrapping_add(AUDIO_SND_ROOT), ROOT1);
        put32(c, SELF1.wrapping_add(RING_ARRAY), ARRAY1);
        let handles = [0x1234u32, 0xffff_ffff, 0, r.next_u32()];
        let event: u64;
        let (size, head, tail) = match seed % 8 {
            0 => {
                event = 7;
                match (seed / 8) % 6 {
                    0 => (5, 2, 2),
                    1 => (5, 0, 11),
                    2 => (5, 1, 11),
                    3 => (0, 0, 0),
                    4 => (0xffff_fffb_u32, 0, 10),
                    _ => (0xffff_fffb_u32, 0, 9),
                }
            }
            1 => {
                event = 7;
                for rec in 0..4u32 {
                    let base = ARRAY1 + 20 * rec;
                    put32(c, base, 7);
                    put32(c, base + 4, handles[rec as usize]);
                    put32(c, base + 8, r.next_u32());
                    put32(c, base + 12, 1);
                    put32(c, base + 16, r.next_u32());
                }
                put32(c, ARRAY1 + 4 * 20, 7);
                put32(c, ARRAY1 + 4 * 21, r.next_u32() | 1);
                put32(c, ARRAY1 + 4 * 22, r.next_u32());
                put32(c, ARRAY1 + 4 * 23, 1);
                (25, 24, 0)
            }
            2 => {
                event = 7;
                for rec in 0..4u32 {
                    let base = ARRAY1 + 20 * rec;
                    put32(c, base, 7);
                    put32(c, base + 4, handles[rec as usize]);
                    put32(c, base + 8, r.next_u32());
                    put32(c, base + 12, 0);
                    put32(c, base + 16, r.next_u32());
                }
                put32(c, ARRAY1 + 4 * 20, 7);
                put32(c, ARRAY1 + 4 * 21, r.next_u32());
                put32(c, ARRAY1 + 4 * 22, r.next_u32());
                put32(c, ARRAY1 + 4 * 23, 0);
                (25, 24, 0)
            }
            3 => {
                event = 0x55;
                let small = [0u32, 1, 0xffff_ffff, 2, 3, 0x8000_0000];
                for i in 0..48u32 {
                    put32(c, ARRAY1 + 4 * i, small[(i as usize) % small.len()]);
                }
                (5, 4, 0)
            }
            4 => {
                event = 0x66;
                let small = [0xffff_ffffu32, 0, 1, 0xffff_fffe, 2];
                for i in 0..48u32 {
                    put32(c, ARRAY1 + 4 * i, small[(i as usize) % small.len()]);
                }
                (0, 3, 0)
            }
            5 => {
                put32(c, ARRAY1, 7);
                put32(c, ARRAY1 + 4, 0x1234);
                put32(c, ARRAY1 + 8, r.next_u32());
                put32(c, ARRAY1 + 12, 1);
                put32(c, ARRAY1 + 16, r.next_u32());
                event = if (seed / 8) % 2 == 0 { 7 } else { 8 };
                (0xffff_fffb_u32, 11, 0)
            }
            6 => {
                for rec in 0..4u32 {
                    let base = ARRAY1 + 20 * rec;
                    put32(c, base, 1);
                    put32(c, base + 4, handles[rec as usize]);
                    put32(c, base + 8, r.next_u32());
                    put32(c, base + 12, 1);
                    put32(c, base + 16, r.next_u32());
                }
                put32(c, ARRAY1 + 4 * 20, 1);
                put32(c, ARRAY1 + 4 * 21, r.next_u32());
                put32(c, ARRAY1 + 4 * 22, r.next_u32());
                put32(c, ARRAY1 + 4 * 23, 1);
                event = ((1u64 << 32) | 1) ^ (((seed as u64) >> 1) << 40);
                (10, 9, 0)
            }
            _ => {
                event = 7;
                let sizes = [3u32, 4, 5, 8];
                let size = sizes[((seed / 8) % 4) as usize];
                let head = r.next_u32() % (size + 1);
                let tail = r.next_u32() % (size + 1);
                put32(c, ARRAY1, 7);
                put32(c, ARRAY1 + 12, 1);
                put32(c, ARRAY1 + 20, 7);
                put32(c, ARRAY1 + 32, 1);
                (size, head, tail)
            }
        };
        put32(c, SELF1.wrapping_add(RING_SIZE), size);
        put32(c, SELF1.wrapping_add(RING_HEAD), head);
        put32(c, SELF1.wrapping_add(RING_TAIL), tail);
        c.g[A0][0] = sx(SELF1);
        c.g[A1][0] = event;
        adopt_vbases(c, seed, &[SELF1 + AUDIO_SND_ROOT, ROOT1]);
    }

    // Branches: count <= 0 (head == tail, negative remainder, size 0/negative), count > 0 with
    // matched records (stop flag nonzero -> StopHandle; stop flag zero -> no call), mismatches
    // pushing five words back (full and non-full ring, empty mid-record pops, size 0 and negative
    // size), noncanonical high word in the event comparison, and wrapped/random ring positions.
    #[test]
    fn ssx_audio_system_stop_tracked_sounds_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_00295cc8__generated,
            a_ssx_audio_system_stop_tracked_sounds,
            160,
            &|c, seed| setup_f1(c, seed),
        );
    }

    // --- SSXAudioSystem_OnBoostMeterMessage. ---------------------------------------------------

    const SELF2: u32 = DATA + 0x20000;
    const OBJ2: u32 = DATA + 0x26000;
    const ROOT2: u32 = DATA + 0x27000;
    const OWNER2: u32 = DATA + 0x28000;
    const ROOT2B: u32 = DATA + 0x29000;
    const OWNER2B: u32 = DATA + 0x2a000;

    fn setup_f2(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0029_9638, 0);
        c.pc = 0x0029_9638;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        arm(c);
        reset_cfg(c);
        fill(c, &mut r, OBJ2, 0x900 / 4);
        put32(c, ROOT2, OWNER2);
        put32(c, ROOT2B, OWNER2B);
        put32(c, SELF2.wrapping_add(AUDIO_SND_ROOT), ROOT2);
        let replay = match seed % 23 {
            0 => 1u64,
            1 => 1u64 << 32,
            2 => u64::MAX,
            _ => 0,
        };
        put64(c, CFG + CFG_REPLAY_V0, replay);
        let gain = ((0x2000_0000u64 + seed as u64) << 32) | (0x1234_5678u64 ^ seed as u64);
        put64(c, CFG + CFG_GAIN, gain);
        let human = if seed % 8 == 0 {
            0
        } else if seed % 16 == 1 {
            0xffff_ffff
        } else {
            1 + r.next_u32()
        };
        let local = if seed % 8 == 1 {
            0
        } else if seed % 16 == 2 {
            0xffff_ffff
        } else {
            1 + r.next_u32()
        };
        put32(c, OBJ2.wrapping_add(RIDER_HUMAN), human);
        put32(c, OBJ2.wrapping_add(RIDER_LOCAL), local);
        let finish_bits = match seed % 9 {
            0 => 0x3f80_0000,
            1 => 0x0000_0000,
            2 => 0x8000_0000,
            3 => 0xbf80_0000,
            4 => 0xc0a0_0000,
            5 => 0x7fc0_0000,
            6 => 0x0000_0001,
            7 => 0xbf80_0001,
            _ => r.next_u32(),
        };
        put32(c, OBJ2.wrapping_add(RIDER_FINISH_TIME), finish_bits);
        let level = match seed % 8 {
            0 => 10,
            1 => 5,
            2 => 9,
            3 => 4,
            4 => 0,
            5 => 0xffff_ffff,
            _ => r.next_u32() % 12,
        };
        put32(c, OBJ2.wrapping_add(RIDER_UBER_LEVEL), level);
        put32(c, CFG + CFG_TIMER_MUTATE, r.next_u32() % 2);
        put32(
            c,
            CFG + CFG_LEVEL_AFTER,
            [10, 4, 7][(r.next_u32() % 3) as usize],
        );
        put32(
            c,
            SELF2.wrapping_add(AUDIO_TURBO_REF),
            if seed % 3 == 0 { 0 } else { r.next_u32() | 1 },
        );
        put32(c, CFG + CFG_SELF, SELF2);
        if seed % 5 == 0 {
            put32(c, CFG + CFG_KILL_MUTATE, 1);
            put32(
                c,
                CFG + CFG_REF_AFTER,
                if seed % 2 == 0 { 0 } else { r.next_u32() | 1 },
            );
        }
        if seed % 7 == 3 {
            put32(c, CFG + CFG_SAY_MUTATE, 1);
            put32(c, CFG + CFG_NEW_ROOT, ROOT2B);
        }
        let key1 = if seed % 4 == 0 {
            0x0029_0018_ffff_0000u64
        } else {
            ((0x2000_0000u64 + seed as u64) << 32) | (0xffff_0000u64 | seed as u64)
        };
        let key2 = if seed % 4 == 1 {
            0x0029_8d88_ffff_0000u64
        } else {
            ((0x5000_0000u64 + seed as u64) << 32) | (0x8000_0000u64 | seed as u64)
        };
        put64(c, TIMER_KEY_BOOST_2D, key1);
        put64(c, TIMER_KEY_TURBO_USE, key2);
        c.g[A0][0] = sx(SELF2);
        c.g[A1][0] = sx(OBJ2);
        adopt_vbases(c, seed, &[SELF2 + AUDIO_SND_ROOT, ROOT2, ROOT2B]);
        hold_live::<Rider>(c, OBJ2);
    }

    // Branches: replay nonzero (low/high/noncanonical) early return; human zero; local zero
    // (negative local words count as nonzero); finish >= 0 (positive, zero, -0.0, denormal, NaN
    // bit patterns) vs negative; uber level 10 / 5..9 / below 5 (negative included); the two
    // timer AddTimer calls with whole 64-bit keys and all eight lanes journalled; the
    // level read after the first AddTimer, the root pointer re-read after ArcadeSay and the
    // turbo-ref re-read after KillTimersByCallback (mutating fakes).
    #[test]
    fn ssx_audio_system_on_boost_meter_message_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_00299638__generated,
            a_ssxaudio_on_boost_meter_message,
            120,
            &|c, seed| setup_f2(c, seed),
        );
    }

    // --- SSXAudioSystem_PlayMeterFullSound. ----------------------------------------------------

    const SELF3: u32 = DATA + 0x20000;
    const OBJ3: u32 = DATA + 0x21000;
    const MON3: u32 = DATA + 0x22000;
    const OWNER3: u32 = DATA + 0x23000;
    const ROOT3: u32 = DATA + 0x24000;
    const OWNER3A: u32 = DATA + 0x25000;
    const ROOT3A: u32 = DATA + 0x26000;
    const MODULE3: u32 = DATA + 0x27000;
    const BUF3: u32 = DATA + 0x30000;
    const MON_RECORDS: u32 = BUF3;
    const MON_T34: u32 = BUF3 + 0x100;
    const MON_T38: u32 = BUF3 + 0x140;
    const MON_T3C: u32 = BUF3 + 0x180;
    const MON_T60: u32 = BUF3 + 0x1c0;
    const MON_T64: u32 = BUF3 + 0x200;
    const MON_T68: u32 = BUF3 + 0x240;
    const MON_T6C: u32 = BUF3 + 0x280;
    const MON_T70: u32 = BUF3 + 0x2c0;
    const MON_T74: u32 = BUF3 + 0x300;
    const MON_T78: u32 = BUF3 + 0x340;
    const MON_T7C: u32 = BUF3 + 0x380;
    const MON_T80: u32 = BUF3 + 0x3c0;
    const MON_T84: u32 = BUF3 + 0x400;
    const SELF_BANK: u32 = BUF3 + 0x440;
    const SELF_SAMPLE: u32 = BUF3 + 0x480;
    const OWN_RECORDS: u32 = BUF3 + 0x500;
    const OWN_T38: u32 = BUF3 + 0x600;
    const OWN_GAINS: u32 = BUF3 + 0x700;
    const ALIAS_GAINS: u32 = BUF3 + 0x1000;
    const ALIAS_RECORDS: u32 = BUF3 + 0x2000;

    fn setup_f3(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0029_97b8, 0);
        c.pc = 0x0029_97b8;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        arm(c);
        reset_cfg(c);
        fill(c, &mut r, SELF3, 0x120 / 4);
        fill(c, &mut r, OBJ3, 0x900 / 4);
        fill(c, &mut r, MON3, 0x280 / 4);
        fill(c, &mut r, OWNER3, 0x300 / 4);
        fill(c, &mut r, ROOT3, 0x10 / 4);
        fill(c, &mut r, OWNER3A, 0x400 / 4);
        fill(c, &mut r, ROOT3A, 0x10 / 4);
        fill(c, &mut r, MODULE3, 0x300 / 4);
        fill(c, &mut r, BUF3, 0x800 / 4);
        fill(c, &mut r, ALIAS_GAINS, 0x400 / 4);
        fill(c, &mut r, ALIAS_RECORDS, 0x1000 / 4);

        let replay = match seed % 23 {
            0 => 1u64,
            1 => 1u64 << 32,
            2 => u64::MAX,
            _ => 0,
        };
        put64(c, CFG + CFG_REPLAY_V0, replay);
        let busy = match seed % 13 {
            0 => 1u64,
            1 => 1u64 << 32,
            2 => 0xdead_beef_0000_0001u64,
            _ => 0,
        };
        put64(c, CFG + CFG_BUSY, busy);
        put64(
            c,
            CFG + CFG_GAIN,
            ((0x3000_0000u64 + seed as u64) << 32) | (0xabcd_ef01u64 ^ seed as u64),
        );
        put32(c, CFG + CFG_MODULE, MODULE3);
        let replay_ptr = DATA + 0x27600;
        put32(c, MODULE3.wrapping_add(MODULE_REPLAY), replay_ptr);
        let state = match seed % 11 {
            4 => 3,
            7 => r.next_u32(),
            _ => 4,
        };
        put32(c, MODULE3.wrapping_add(MODULE_STATE), state);

        let human = if seed % 8 == 0 {
            0
        } else if seed % 16 == 1 {
            0xffff_ffff
        } else {
            1 + r.next_u32()
        };
        let local = if seed % 8 == 1 {
            0
        } else if seed % 16 == 2 {
            0xffff_ffff
        } else {
            1 + r.next_u32()
        };
        put32(c, OBJ3.wrapping_add(RIDER_HUMAN), human);
        put32(c, OBJ3.wrapping_add(RIDER_LOCAL), local);
        let finish_bits = match seed % 9 {
            0 => 0x3f80_0000,
            1 => 0x0000_0000,
            2 => 0x8000_0000,
            3 => 0x7fc0_0000,
            4 => 0x0000_0001,
            5 => 0xbf80_0000,
            6 => 0xc0a0_0000,
            7 => 0xbf80_0001,
            _ => 0xbf00_0000,
        };
        put32(c, OBJ3.wrapping_add(RIDER_FINISH_TIME), finish_bits);
        let flags = match seed % 7 {
            0 => 1u32,
            1 => 3,
            2 => 0x8000_0001,
            3 => 2,
            4 => 4,
            5 => 0xffff_fffe,
            _ => 0,
        };
        put32(c, GAME_GP.wrapping_sub(GP_RACE_FLAGS), flags);

        put32(c, SELF3 + AUDIO_MONITOR, MON3);
        put32(c, SELF3.wrapping_add(AUDIO_PUSH_BANK), SELF_BANK);
        put32(c, SELF3.wrapping_add(AUDIO_PUSH_SAMPLE), SELF_SAMPLE);
        put32(c, SELF3.wrapping_add(AUDIO_SND_ROOT), ROOT3);

        let mcount = (seed % 3) as u32;
        put32(c, MON3.wrapping_add(PUSH_COUNT), mcount);
        for (off, ptr) in [
            (QUEUE_RECORDS, MON_RECORDS),
            (QUEUE_TABLE_34, MON_T34),
            (QUEUE_TABLE_38, MON_T38),
            (QUEUE_TABLE_3C, MON_T3C),
            (QUEUE_TABLE_60, MON_T60),
            (QUEUE_TABLE_64, MON_T64),
            (QUEUE_TABLE_68, MON_T68),
            (QUEUE_TABLE_6C, MON_T6C),
            (QUEUE_TABLE_70, MON_T70),
            (QUEUE_TABLE_74, MON_T74),
            (QUEUE_TABLE_78, MON_T78),
            (QUEUE_TABLE_7C, MON_T7C),
            (QUEUE_TABLE_80, MON_T80),
            (QUEUE_TABLE_84, MON_T84),
        ] {
            put32(c, MON3.wrapping_add(PUSH_QUEUE).wrapping_add(off), ptr);
        }

        let alias = seed % 9 == 8;
        if alias {
            put32(c, OWNER3A.wrapping_add(PUSH_COUNT), 0);
            put32(
                c,
                OWNER3A.wrapping_add(PUSH_QUEUE).wrapping_add(QUEUE_RECORDS),
                ALIAS_RECORDS,
            );
            put32(
                c,
                OWNER3A
                    .wrapping_add(PUSH_QUEUE)
                    .wrapping_add(QUEUE_TABLE_38),
                OWNER3A.wrapping_add(PUSH_COUNT),
            );
            put32(c, OWNER3A.wrapping_add(OWNER_GAINS), ALIAS_GAINS);
            let val = match (seed % 5) % 3 {
                0 => (-5i32) as u32,
                1 => 50,
                _ => 200,
            };
            put32(c, OWNER3A.wrapping_add(0x3f0), val);
            put32(c, ROOT3, OWNER3A);
        } else {
            put32(c, OWNER3.wrapping_add(PUSH_COUNT), ((seed / 3) % 2) as u32);
            put32(
                c,
                OWNER3.wrapping_add(PUSH_QUEUE).wrapping_add(QUEUE_RECORDS),
                OWN_RECORDS,
            );
            put32(
                c,
                OWNER3.wrapping_add(PUSH_QUEUE).wrapping_add(QUEUE_TABLE_38),
                OWN_T38,
            );
            put32(c, OWNER3.wrapping_add(OWNER_GAINS), OWN_GAINS);
            put32(c, ROOT3, OWNER3);
        }
        c.g[A0][0] = sx(SELF3);
        c.g[A1][0] = sx(OBJ3);
        adopt_vbases(
            c,
            seed,
            &[SELF3 + AUDIO_MONITOR, SELF3 + AUDIO_SND_ROOT, ROOT3],
        );
        hold_live::<Rider>(c, OBJ3);
    }

    // Branches: replay nonzero (low/high/noncanonical) return; human/local zero and negative
    // nonzero; finish >= 0 / < 0; race-flag bit set/clear; getGame + isPauseAI zero and
    // nonzero (low/high); game-flow state 4 vs other; the full-meter push path with monitor
    // count 0/1/2, template copy, per-entry tables, memset, push bank/sample, distinct and
    // alias owner queues (clamp result 0 / 50 / 127), getGame called twice, gain pointer store
    // and Audio_PlayPushedSound.
    #[test]
    fn ssx_audio_system_play_meter_full_sound_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_002997b8__generated,
            a_ssx_audio_system_play_meter_full_sound,
            180,
            &|c, seed| setup_f3(c, seed),
        );
    }
}
