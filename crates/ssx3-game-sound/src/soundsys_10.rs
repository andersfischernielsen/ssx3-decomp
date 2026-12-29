//! `soundsys_10` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md` cluster n20, list `list-n20-sound-soundsys-10`): the tracked-sound
//! ring push/pop, the boost start sounds and the boost-empty sound.
//!
//! The audio system, its monitor/push queue, the MIDI-bank-like record arrays and the tracked
//! sound ring stay in guest RAM at their addresses and layouts because other areas are still
//! register-level; fields are accessed through named offsets. Calls to every other function stay
//! calls by address (`gcall` / `call_ptr` with whole registers only where a 64-bit key or answer
//! is passed), so the call logs match the old bodies' (same-unit helpers included).
//!
//! No guest-stack scratch is used: the only borrowed buffer is the monitor push queue in guest
//! RAM, filled by this code and handed to the legacy `memset`, gain lookup and playback calls.
//! Not reproduced on purpose: cycle charges, stack frames and saved registers, the `divide`
//! HI/LO leftovers, the `v0` leftovers of void functions, register garbage left for callees that
//! do not read it, and the stale argument lanes the old inline push sequence leaves in `t1`
//! (`0x18`) and `a3` (`0x64`). No kernel services are used (the sound calls are guest calls).

use crate::abi::{arg, arg64, div};
use crate::call::{JOB_RA, Unwound, call_ptr, gcall};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{
    BANK_MANAGER, SsxAudio, read_audio, read_audio_base, with_audio, with_audio_base,
};
use ssx3_game_base::race::read_rider;
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BANK_MONITOR_STOP_HANDLE: u32 = 0x002a_d5f0;
const BANK_MONITOR_KILL_TIMERS_BY_CALLBACK: u32 = 0x002a_dde0;
const SSX_AUDIO_SYSTEM_IS_REPLAY_PLAYING: u32 = 0x0028_8ae0;
const AUDIO_PLAY_PUSHED_SOUND: u32 = 0x0029_06b8;

// --- Guest state and offsets. ------------------------------------------------------------------

/// Tracked-sound ring on `SSXAudioSystem` (`+0x597c`, `play_history`): capacity, data pointer,
/// head, tail.
#[cfg(test)]
const TS_RING: u32 = 0x597c;
#[cfg(test)]
const TS_RING_DATA: u32 = 0x4;
#[cfg(test)]
const TS_RING_HEAD: u32 = 0x8;
#[cfg(test)]
const TS_RING_TAIL: u32 = 0xc;
/// The stream-array pointer whose first word holds the bank monitor (`+0x118`,
/// `_vb$10cStreamSys`; it and the word it names, `_vb$12cBankManager`, are typed `VbPtr`s read
/// with `vbase`).
const TS_MGR: u32 = 0x118;
/// The push queue inside the object whose first word `sys` points at (`+0x1d8`).
const TS_BANK_MONITOR: u32 = 0x1d8;

/// `SSXAudioSystem`: the monitored push object (`+0`, a virtual-base pointer), the bank/sample
/// tables (`+4`/`+8`, `bank_sys_bank`/`bank_sys_patch`), the sound-root pointer (`+0x118`, a
/// virtual-base pointer), the boost start handle (`+0x59e0`) and start count (`+0x59e4`). The
/// virtual-base words are typed `VbPtr`s, read with `vbase`.
const AUDIO_SYS_MONITOR: u32 = 0x0;
#[cfg(test)]
const AUDIO_SYS_PUSH_BANK: u32 = 0x4;
#[cfg(test)]
const AUDIO_SYS_PUSH_SAMPLE: u32 = 0x8;
const AUDIO_SYS_SND_ROOT: u32 = 0x118;
#[cfg(test)]
const BOOST_COUNT: u32 = 0x59e4;

/// The boost timer callback key (`D_004A36A8`, 8 bytes).
const BOOST_TIMER_KEY: u32 = 0x004a_36a8;

/// Push queue (`monitor + 0x1d8`) and the monitor fields beside it: the 24-byte record template
/// (`+0x1dc`, an unnamed `SNDPLAYOPTS` block), the push count (`+0x1f4`, `opts_inst`), the inline
/// handle array (`+0x1fc`, `opts_position`), the per-entry parameter tables
/// (`queue + 0x34/0x38/0x3c/0x60..0x84`, the `opts_*` pointers), the record array
/// (`queue + 0x20`, `opts_current`) and the channel-gain array (`+0x214`, `opts_vol_control`).
const MONITOR_PUSH_QUEUE: u32 = 0x1d8;
#[cfg(test)]
const MONITOR_PUSH_COUNT: u32 = 0x1f4;
const MONITOR_PUSH_HANDLE: u32 = 0x1fc;
const MONITOR_TEMPLATE_0: u32 = 0x1dc;
const MONITOR_TEMPLATE_1: u32 = 0x1e4;
const MONITOR_TEMPLATE_2: u32 = 0x1ec;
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
const PLAY_RECORD_SIZE: u32 = 24;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Call `target` with whole 64-bit `a0`..`a3` (unspecified lanes zeroed), returning the whole
/// 64-bit `v0`.
fn call_wide(c: &mut Cpu, target: u32, args: &[u64]) -> R<u64> {
    for i in 0..4 {
        c.g[A0 + i][0] = args.get(i).copied().unwrap_or(0);
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// A word of the audio system around the bank manager at `man` (its play-option stack).
pub(crate) fn bm<T>(c: &mut Cpu, man: u32, f: impl FnOnce(&SsxAudio) -> T) -> T {
    read_audio_base(c, man, BANK_MANAGER, f)
}

/// Change the audio system around the bank manager at `man`.
pub(crate) fn bm_mut<T>(c: &mut Cpu, man: u32, f: impl FnOnce(&mut SsxAudio) -> T) -> T {
    with_audio_base(c, man, BANK_MANAGER, f)
}

/// `mPosition[count] = value`: the position-pointer array inline in the bank manager at
/// `monitor` (`opts_position`; a count past it stays a guest write).
pub(crate) fn set_position(c: &mut Cpu, monitor: u32, count: u32, value: u32) {
    if (count as usize) < 4 {
        bm_mut(c, monitor, |a| a.opts_position[count as usize] = value);
    } else {
        let at = monitor
            .wrapping_add(MONITOR_PUSH_HANDLE)
            .wrapping_add(count.wrapping_mul(4));
        wr32(c, at, value);
    }
}

/// `mCallback[count] = key` (the 8-byte member-function pointer `opts_callback[count]`, written
/// unaligned; a count past the four levels stays a guest write).
pub(crate) fn set_callback(c: &mut Cpu, monitor: u32, count: u32, key: u64) {
    let typed = bm_mut(c, monitor, |a| {
        a.opts_callback.get_mut(count as usize).map(|m| {
            m.delta = key as u16 as i16;
            m.index = (key >> 16) as u16 as i16;
            m.pfn = (key >> 32) as u32;
        })
    });
    if typed.is_none() {
        let at = monitor
            .wrapping_add(MONITOR_PUSH_QUEUE)
            .wrapping_add(QUEUE_SLOTS)
            .wrapping_add(count.wrapping_shl(3));
        Addr(at).write_u64_unaligned(c, key);
    }
}

/// `table[count * stride + extra] = value`: `count` (`opts_inst`) and the `opts_*` table pointer
/// `field` reads are read at the write, as the old bodies do.
pub(crate) fn table_set(
    c: &mut Cpu,
    monitor: u32,
    field: fn(&SsxAudio) -> u32,
    stride: u32,
    extra: u32,
    value: u32,
) {
    let count = bm(c, monitor, |a| a.opts_inst as u32);
    let table = bm(c, monitor, field);
    let at = table
        .wrapping_add(count.wrapping_mul(stride))
        .wrapping_add(extra);
    wr32(c, at, value);
}

/// Drop the oldest entry of the tracked-sound ring (6 of the 5-int slots wrap tail at capacity).
fn ring_drop(c: &mut Cpu, sys: u32) {
    let (head, tail, cap) = read_audio(c, sys, |a| {
        (
            a.play_history.head,
            a.play_history.tail,
            a.play_history.array_size,
        )
    });
    if head != tail {
        let next = tail.wrapping_add(1);
        with_audio(c, sys, |a| {
            a.play_history.tail = if next >= cap { 0 } else { next };
        });
    }
}

/// Push one 32-bit value into the tracked-sound ring: `(head + 1) % cap` (signed 32-bit divide as
/// the old body does) decides "full"; when not full, store at `data[head]` and advance head with
/// the same signed wrap check.
fn ring_push(c: &mut Cpu, sys: u32, value: u32) {
    let (head, cap, tail) = read_audio(c, sys, |a| {
        (
            a.play_history.head,
            a.play_history.array_size,
            a.play_history.tail,
        )
    });
    let n = (head as u32).wrapping_add(1);
    let (_, rem) = div(c, n, cap as u32);
    if rem != tail as u32 {
        let (head, data) = read_audio(c, sys, |a| (a.play_history.head, a.play_history.array));
        c.sw(((head as u32) << 2).wrapping_add(data), value as u64);
        let (head, cap) = read_audio(c, sys, |a| (a.play_history.head, a.play_history.array_size));
        let next_head = head.wrapping_add(1);
        with_audio(c, sys, |a| {
            a.play_history.head = if next_head >= cap { 0 } else { next_head };
        });
    }
}

/// `void SSXAudioSystem_TrackSound(SSXAudioSystem* self, int evt, int h, int t, int a, int idx)`
/// (0x295628): push five ints onto the tracked-sound ring; when the ring is full, drop the oldest
/// entry and stop its sound handle (`second int`) through `BankMonitor_StopHandle(bm, handle, 1,
/// 0.0)`.
pub fn ssx_audio_system_track_sound(
    c: &mut Cpu,
    this: u32,
    evt: u32,
    h: u32,
    t: u32,
    a: u32,
    idx: u32,
) -> R<()> {
    let (head, cap, tail) = read_audio(c, this, |a| {
        (
            a.play_history.head,
            a.play_history.array_size,
            a.play_history.tail,
        )
    });
    let n = (head as u32).wrapping_add(1);
    let (_, rem) = div(c, n, cap as u32);
    if rem == tail as u32 {
        if head != tail {
            let next = tail.wrapping_add(1);
            with_audio(c, this, |a| {
                a.play_history.tail = if next >= cap { 0 } else { next };
            });
        }
        let mgr = vbase(c, this.wrapping_add(TS_MGR));
        let bank_owner = vbase(c, mgr);
        let (head2, tail2) = read_audio(c, this, |a| (a.play_history.head, a.play_history.tail));
        let monitor = bank_owner.wrapping_add(TS_BANK_MONITOR);
        let handle = if head2 != tail2 {
            let tail3 = tail2;
            let next2 = tail3.wrapping_add(1);
            let (data, cap2) = read_audio(c, this, |a| {
                (a.play_history.array, a.play_history.array_size)
            });
            let at = ((tail3 as u32) << 2).wrapping_add(data);
            let handle = c.lw(at) as u32;
            with_audio(c, this, |a| {
                a.play_history.tail = if next2 >= cap2 { 0 } else { next2 };
            });
            handle
        } else {
            u32::MAX
        };
        c.f[12] = FpuF32::ZERO.0;
        gcall(c, BANK_MONITOR_STOP_HANDLE, [monitor, handle, 1])?;
        ring_drop(c, this);
        ring_drop(c, this);
        ring_drop(c, this);
    }
    ring_push(c, this, evt);
    ring_push(c, this, h);
    ring_push(c, this, t);
    ring_push(c, this, a);
    ring_push(c, this, idx);
    Ok(())
}

/// One table entry write of the inline push-and-play sequence: `table[cursor] = value` at
/// `+extra`, with `cursor = monitor->pushCount` re-read each time and `table` the `opts_*`
/// pointer `field` reads.
fn boost_store(
    c: &mut Cpu,
    monitor: u32,
    field: fn(&SsxAudio) -> u32,
    shift: u32,
    extra: u32,
    value: u32,
) {
    let count = bm(c, monitor, |a| a.opts_inst as u32);
    let base = bm(c, monitor, field);
    let at = base
        .wrapping_add(count.wrapping_shl(shift))
        .wrapping_add(extra);
    wr32(c, at, value);
}

/// The inlined `PushPlayParams` + `PlaySound` sequence shared by the boost sounds: bump the push
/// count, copy the 24-byte template into the queue record, fill the tables, zero the slot,
/// look up the channel gain and play the pushed sound (`sys` in `a0`, returning the play handle).
fn boost_push_and_play(c: &mut Cpu, sys: u32, sound: u32) -> R<u32> {
    let monitor = vbase(c, sys.wrapping_add(AUDIO_SYS_MONITOR));
    let queue = monitor.wrapping_add(MONITOR_PUSH_QUEUE);
    let count = bm(c, monitor, |a| a.opts_inst as u32);
    bm_mut(c, monitor, |a| a.opts_inst = count.wrapping_add(1) as i32);
    let count = bm(c, monitor, |a| a.opts_inst as u32);
    let records = bm(c, monitor, |a| a.opts_current);
    let record = records.wrapping_add(count.wrapping_mul(PLAY_RECORD_SIZE));
    let w0 = Addr(monitor.wrapping_add(MONITOR_TEMPLATE_0)).read_u64_unaligned(c);
    let w1 = Addr(monitor.wrapping_add(MONITOR_TEMPLATE_1)).read_u64_unaligned(c);
    let w2 = Addr(monitor.wrapping_add(MONITOR_TEMPLATE_2)).read_u64_unaligned(c);
    Addr(record).write_u64_unaligned(c, w0);
    Addr(record.wrapping_add(8)).write_u64_unaligned(c, w1);
    Addr(record.wrapping_add(0x10)).write_u64_unaligned(c, w2);
    let count = bm(c, monitor, |a| a.opts_inst as u32);
    // `mPosition[mInst] = 0`, the array inline in the object.
    if (count as usize) < 4 {
        bm_mut(c, monitor, |a| a.opts_position[count as usize] = 0);
    } else {
        let at = monitor
            .wrapping_add(count.wrapping_shl(2))
            .wrapping_add(MONITOR_PUSH_HANDLE);
        wr32(c, at, 0);
    }
    boost_store(c, monitor, |a| a.opts_pos_static, 2, 0, 0);
    let count = bm(c, monitor, |a| a.opts_inst as u32);
    let count2 = bm(c, monitor, |a| a.opts_inst as u32);
    let records = bm(c, monitor, |a| a.opts_current);
    let priorities = bm(c, monitor, |a| a.opts_base_vol);
    let src = records.wrapping_add(count2.wrapping_mul(PLAY_RECORD_SIZE));
    let dst = priorities.wrapping_add(count.wrapping_shl(2));
    let first = Addr(src).lb(c);
    wr32(c, dst, first as u32);
    boost_store(c, monitor, |a| a.opts_vol_control, 2, 0, 0);
    let count = bm(c, monitor, |a| a.opts_inst as u32);
    let slots = queue
        .wrapping_add(QUEUE_SLOTS)
        .wrapping_add(count.wrapping_shl(3));
    c.lend_at(&[slots], |c| {
        ssx3_game_libc::mem::call_memset(c, slots, 0, 8)
    })?;
    boost_store(c, monitor, |a| a.opts_ptr, 2, 0, 0);
    boost_store(c, monitor, |a| a.opts_viewport, 2, 0, 0);
    boost_store(c, monitor, |a| a.opts_vanish, 2, 0, 0);
    boost_store(c, monitor, |a| a.opts_radius, 2, 0, 0);
    boost_store(c, monitor, |a| a.opts_delay, 4, 4, 0);
    boost_store(c, monitor, |a| a.opts_delay, 4, 0, 0x64);
    boost_store(c, monitor, |a| a.opts_delay, 4, 8, 0x5a);
    boost_store(c, monitor, |a| a.opts_delay, 4, 0xc, 0x32);
    boost_store(c, monitor, |a| a.opts_external_vol, 2, 0, 0);
    boost_store(c, monitor, |a| a.opts_two_player_pan, 2, 0, 0);
    boost_store(c, monitor, |a| a.opts_two_player_side, 2, 0, 0);
    boost_store(c, monitor, |a| a.opts_map_to_max_vol, 2, 0, 0x7f);
    boost_store(c, monitor, |a| a.opts_close_on_end, 2, 0, 1);
    let mon = vbase(c, sys.wrapping_add(AUDIO_SYS_MONITOR));
    let bank_table = read_audio(c, sys, |a| a.bank_sys_bank);
    let count = bm(c, mon, |a| a.opts_inst as u32);
    wr32(c, bank_table.wrapping_add(count.wrapping_shl(2)), 0);
    let mon = vbase(c, sys.wrapping_add(AUDIO_SYS_MONITOR));
    let sample_table = read_audio(c, sys, |a| a.bank_sys_patch);
    let count = bm(c, mon, |a| a.opts_inst as u32);
    wr32(c, sample_table.wrapping_add(count.wrapping_shl(2)), sound);
    let root = vbase(c, sys.wrapping_add(AUDIO_SYS_SND_ROOT));
    let gain = crate::audio_update::call_get_channel_gain_ptr(c, sys, 9, 0)?;
    let owner = vbase(c, root);
    let count = bm(c, owner, |a| a.opts_inst as u32);
    let gains = bm(c, owner, |a| a.opts_vol_control);
    wr32(c, gains.wrapping_add(count.wrapping_shl(2)), gain);
    gcall(c, AUDIO_PLAY_PUSHED_SOUND, [sys, owner, gains])
}

/// `void SSXAudioSystem_StartBoostSound(SSXAudioSystem* self, Rider* rider, int withVoice)`
/// (0x298d90): unless replay playback is on or the rider's boost is off, cancel the boost timers,
/// play the start sound (0x7a, only while the start count is zero, its handle kept at `+0x59e0`),
/// play the boost voice (0x4a) when asked, and increment the start count.
pub fn ssx_audio_system_start_boost_sound(
    c: &mut Cpu,
    sys: u32,
    rider: u32,
    with_voice: u64,
) -> R<()> {
    let replay = call_wide(
        c,
        SSX_AUDIO_SYSTEM_IS_REPLAY_PLAYING,
        &[sx(sys), sx(rider), with_voice],
    )?;
    if replay != 0 {
        return Ok(());
    }
    let (human, local) = read_rider(c, rider, |x| (x.is_human, x.is_local));
    if human == 0 || local == 0 {
        return Ok(());
    }
    let mgr = vbase(c, sys.wrapping_add(AUDIO_SYS_SND_ROOT));
    let key = Addr(BOOST_TIMER_KEY).read_u64_unaligned(c);
    let owner = vbase(c, mgr);
    let monitor = owner.wrapping_add(MONITOR_PUSH_QUEUE);
    call_wide(c, BANK_MONITOR_KILL_TIMERS_BY_CALLBACK, &[sx(monitor), key])?;
    let count = read_audio(c, sys, |a| a.turbo_ref as u32);
    if count == 0 {
        let handle = boost_push_and_play(c, sys, 0x7a)?;
        with_audio(c, sys, |a| a.turbo_handle = handle as i32);
    }
    if with_voice != 0 {
        boost_push_and_play(c, sys, 0x4a)?;
    }
    with_audio(c, sys, |a| a.turbo_ref = a.turbo_ref.wrapping_add(1));
    Ok(())
}

/// `void SSXAudioSystem_PlayBoostEmptySound(SSXAudioSystem* sys, Rider* rider)` (0x299368):
/// outside replays, for a rider whose boost is active and non-empty, cancel the boost timers and
/// push/play sound 0x6c of the monitor's queue.
pub fn ssx_audio_system_play_boost_empty_sound(c: &mut Cpu, sys: u32, rider: u32) -> R<()> {
    let replay = call_wide(c, SSX_AUDIO_SYSTEM_IS_REPLAY_PLAYING, &[sx(sys), sx(rider)])?;
    if replay != 0 {
        return Ok(());
    }
    let (human, local) = read_rider(c, rider, |x| (x.is_human, x.is_local));
    if human == 0 || local == 0 {
        return Ok(());
    }
    let mgr = vbase(c, sys.wrapping_add(AUDIO_SYS_SND_ROOT));
    let key = Addr(BOOST_TIMER_KEY).read_u64_unaligned(c);
    let owner = vbase(c, mgr);
    let monitor = owner.wrapping_add(MONITOR_PUSH_QUEUE);
    call_wide(c, BANK_MONITOR_KILL_TIMERS_BY_CALLBACK, &[sx(monitor), key])?;
    boost_push_and_play(c, sys, 0x6c)?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ssx_audio_system_track_sound(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_track_sound(
        c,
        arg(c, 0),
        arg(c, 1),
        arg(c, 2),
        arg(c, 3),
        arg(c, 4),
        arg(c, 5),
    );
    done_void(c, ra, r);
}

fn a_ssx_audio_system_start_boost_sound(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_start_boost_sound(c, arg(c, 0), arg(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_ssx_audio_system_play_boost_empty_sound(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_play_boost_empty_sound(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
/// SSXAudioSystem_TrackSound called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_track_sound(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
    x5: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00295628;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_track_sound)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4, x5]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64, x1 as u64, x2 as u64, x3 as u64, x4 as u64, x5 as u64, 0, 0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::T1][0] = ssx3_ee_rt::cpu::sx(x5);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = ssx_audio_system_track_sound(c, x0, x1, x2, x3, x4, x5);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0029_5628,
        a_ssx_audio_system_track_sound,
        "SSXAudioSystem_TrackSound",
    ),
    (
        0x0029_8d90,
        a_ssx_audio_system_start_boost_sound,
        "SSXAudioSystem_StartBoostSound",
    ),
    (
        0x0029_9368,
        a_ssx_audio_system_play_boost_empty_sound,
        "SSXAudioSystem_PlayBoostEmptySound",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    const RIDER_AUDIO_HUMAN: u32 = 0x874;
    const RIDER_AUDIO_LOCAL: u32 = 0x87c;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, V0};
    use ssx3_ee_rt::cpu::sx;

    const GATE: u32 = DATA + 0x2370;
    const MAGIC: u32 = 0x5e20_0028;

    // Fixture config / journals: DATA + 0x10000 .. 0x10040.
    const CFG: u32 = DATA + 0x10000;
    const CFG_REPLAY_V0: u32 = 0x00;
    const CFG_GAIN_SEED: u32 = 0x08;
    const CFG_PLAY_SEED: u32 = 0x10;
    const CFG_PLAY_HI: u32 = 0x14;
    const CFG_LOG_KILL_A0: u32 = 0x20;
    const CFG_LOG_KILL_A1: u32 = 0x28;

    // Boost objects: DATA + 0x12000 .. 0x1d000.
    const SYS: u32 = DATA + 0x12000;
    const RIDER: u32 = DATA + 0x18000;
    const MONITOR: u32 = DATA + 0x1a000;
    const ROOT: u32 = DATA + 0x1b000;
    const TABLES: u32 = DATA + 0x1c000;

    // Tracked-sound objects: DATA + 0x20000 .. 0x27a00 (the virtual-base words `TRACK_MGR` and
    // `TRACK_OWNER` past the audio system's extent, as they may be typed objects).
    const TRACK_THIS: u32 = DATA + 0x20000;
    const TRACK_MGR: u32 = DATA + 0x27800;
    const TRACK_OWNER: u32 = DATA + 0x27900;
    const TRACK_DATA: u32 = DATA + 0x27004;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// Adopt the virtual-base words at `words` (`VbPtr`s, their blocks made stale) on about half
    /// the seeds, after every raw write of the fixture.
    fn adopt_vbases(c: &mut Cpu, seed: u32, words: &[u32]) {
        if seed.wrapping_mul(0x9e37_79b9) >> 31 == 1 {
            for &at in words {
                crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, at);
            }
        }
    }

    /// The boost world's three virtual-base words: `SYS + 0`, `SYS + 0x118` and `ROOT`.
    const BOOST_VBASES: [u32; 3] = [SYS + AUDIO_SYS_MONITOR, SYS + AUDIO_SYS_SND_ROOT, ROOT];

    // --- Gated fakes. --------------------------------------------------------------------------

    fn fake_stop_handle(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_stop_handle));
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_kill_timers(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_kill_timers));
        }
        put32(c, CFG + CFG_LOG_KILL_A0, c.g[A0][0] as u32);
        c.bus.write64(CFG + CFG_LOG_KILL_A1, c.g[A1][0]);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_is_replay_playing(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_is_replay_playing));
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_REPLAY_V0);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_channel_gain(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_get_channel_gain));
        }
        let a0 = c.g[A0][0] as u32;
        let a1 = c.g[A1][0] as u32;
        let a2 = c.g[A2][0] as u32;
        let seed = c.bus.read32(CFG + CFG_GAIN_SEED);
        let v = seed ^ a0.rotate_left(7) ^ a1.wrapping_mul(0x0101_0001) ^ a2.rotate_left(13);
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_play_pushed(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_play_pushed));
        }
        let a0 = c.g[A0][0] as u32;
        let a1 = c.g[A1][0] as u32;
        let a2 = c.g[A2][0] as u32;
        let seed = c.bus.read32(CFG + CFG_PLAY_SEED);
        let hi = c.bus.read32(CFG + CFG_PLAY_HI);
        let lo = seed ^ a0.rotate_left(5) ^ a1.wrapping_mul(0x9e37_79b1) ^ a2.rotate_left(11);
        c.g[V0][0] = (hi as u64) << 32 | lo as u64;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_memset(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_memset));
        }
        let dst = c.g[A0][0] as u32;
        let val = c.g[A1][0] as u8;
        let n = c.g[A2][0] as u32;
        for i in 0..n {
            c.bus.write8(dst.wrapping_add(i), val);
        }
        c.g[V0][0] = sx(dst);
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x002a_d5f0, fake_stop_handle, prev_cell(fake_stop_handle));
            hook(0x002a_dde0, fake_kill_timers, prev_cell(fake_kill_timers));
            hook(
                0x0028_8ae0,
                fake_is_replay_playing,
                prev_cell(fake_is_replay_playing),
            );
            hook(
                0x0028_7968,
                fake_get_channel_gain,
                prev_cell(fake_get_channel_gain),
            );
            hook(0x0029_06b8, fake_play_pushed, prev_cell(fake_play_pushed));
            hook(0x0041_6210, fake_memset, prev_cell(fake_memset));
        });
        put32(c, GATE, MAGIC);
    }

    // --- Fixtures. -----------------------------------------------------------------------------

    // `SSXAudioSystem_TrackSound`: ring capacities 1..8, a full ring with head != tail and
    // head == tail (cap 1), pop1 fits / wraps, pop2 present / empty (-1 handle), drops that
    // advance and wrap or skip, pushes that write, skip (full) and reset head at capacity, and
    // signed-remainder values with head 0x7fffffff/tail 0xfffffffe and wrapping data indexes.
    fn track_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        arm(c);
        fill(c, r, TRACK_THIS.wrapping_add(0x5800), 0x200 / 4);
        fill(c, r, TRACK_MGR, 0x20 / 4);
        fill(c, r, TRACK_OWNER, 0x20 / 4);
        fill(c, r, DATA + 0x26f00, 0x300 / 4);
        put32(c, TRACK_THIS + TS_MGR, TRACK_MGR);
        put32(c, TRACK_MGR, TRACK_OWNER);
        let ring = TRACK_THIS + TS_RING;
        let (cap, head, tail) = match seed % 9 {
            0 => (8u32, 2u32, 5u32),
            1 => (8, 2, 3),
            2 => (2, 0, 1),
            3 => (1, 0, 0),
            4 => (4, 1, 2),
            5 => (3, 2, 1),
            6 => (3, 0x7fff_ffff, 0xffff_fffe),
            7 => (8, 7, 0),
            _ => (0, 0, 1),
        };
        put32(c, ring, cap);
        put32(c, ring + TS_RING_DATA, TRACK_DATA);
        put32(c, ring + TS_RING_HEAD, head);
        put32(c, ring + TS_RING_TAIL, tail);
        c.g[A0][0] = sx(TRACK_THIS);
        c.g[A1][0] = r.next_u32() as u64 | ((r.next_u32() as u64) << 32);
        c.g[A2][0] = r.next_u32() as u64 | ((r.next_u32() as u64) << 32);
        c.g[A3][0] = r.next_u32() as u64 | ((r.next_u32() as u64) << 32);
        c.g[T0][0] = r.next_u32() as u64 | ((r.next_u32() as u64) << 32);
        c.g[T1][0] = r.next_u32() as u64 | ((r.next_u32() as u64) << 32);
        adopt_vbases(c, seed, &[TRACK_THIS + TS_MGR, TRACK_MGR]);
    }

    // Common boost world: sys/monitor/root/owner and the queue tables, monitor push count 0 or
    // 1 (so two pushes reach count 2/3 without touching the pointers at queue+0x34..), the key at
    // 0x4a36a8 with a noncanonical high word, and the fake answer seeds.
    fn boost_world(c: &mut Cpu, r: &mut Rng, seed: u32, init_count: u32) {
        arm(c);
        fill(c, r, CFG, 0x40 / 4);
        fill(c, r, SYS, 0x120 / 4);
        fill(c, r, SYS + 0x5900, 0x100 / 4);
        fill(c, r, RIDER, 0x880 / 4);
        fill(c, r, MONITOR, 0x280 / 4);
        fill(c, r, ROOT, 0x20 / 4);
        fill(c, r, TABLES, 0x900 / 4);
        put32(c, SYS + AUDIO_SYS_MONITOR, MONITOR);
        put32(c, SYS + AUDIO_SYS_PUSH_BANK, TABLES + 0x800);
        put32(c, SYS + AUDIO_SYS_PUSH_SAMPLE, TABLES + 0x880);
        put32(c, SYS + AUDIO_SYS_SND_ROOT, ROOT);
        put32(c, ROOT, MONITOR);
        put32(c, MONITOR + MONITOR_PUSH_COUNT, init_count);
        let queue = MONITOR + MONITOR_PUSH_QUEUE;
        put32(c, queue + QUEUE_RECORDS, TABLES);
        put32(c, queue + QUEUE_TABLE_34, TABLES + 0x180);
        put32(c, queue + QUEUE_TABLE_38, TABLES + 0x200);
        put32(c, queue + QUEUE_TABLE_3C, TABLES + 0x280);
        put32(c, queue + QUEUE_TABLE_60, TABLES + 0x300);
        put32(c, queue + QUEUE_TABLE_64, TABLES + 0x380);
        put32(c, queue + QUEUE_TABLE_68, TABLES + 0x400);
        put32(c, queue + QUEUE_TABLE_6C, TABLES + 0x480);
        put32(c, queue + QUEUE_TABLE_70, TABLES + 0x500);
        put32(c, queue + QUEUE_TABLE_74, TABLES + 0x580);
        put32(c, queue + QUEUE_TABLE_80, TABLES + 0x600);
        put32(c, queue + QUEUE_TABLE_84, TABLES + 0x680);
        put32(c, queue + QUEUE_TABLE_78, TABLES + 0x700);
        put32(c, queue + QUEUE_TABLE_7C, TABLES + 0x780);
        let key = ((0x2000_0000u64 + seed as u64) << 32) | (0x1234_5678u64 ^ seed as u64);
        c.bus.write64(BOOST_TIMER_KEY, key);
        put32(c, CFG + CFG_REPLAY_V0, 0);
        put32(c, CFG + CFG_REPLAY_V0 + 4, 0);
        put32(c, CFG + CFG_GAIN_SEED, r.next_u32());
        put32(c, CFG + CFG_PLAY_SEED, r.next_u32());
        put32(c, CFG + CFG_PLAY_HI, 0x9e37_0000 | (r.next_u32() & 0xffff));
        put32(c, CFG + CFG_LOG_KILL_A0, 0);
        c.bus.write64(CFG + CFG_LOG_KILL_A1, 0);
    }

    // `SSXAudioSystem_StartBoostSound`: replay early out (also high-word-only nonzero), inactive
    // rider, zero amount, negative amounts/active words (loaded sign-extended, compared
    // unsigned), start count zero / nonzero, withVoice zero / one / high-word-only, both pushes
    // with a low render count, one push and no push, and monitor push counts 0/1.
    fn start_boost_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let sc = seed % 12;
        let init_count = (seed / 12) % 2;
        boost_world(c, r, seed, init_count);
        let (replay, active, amount, voice, sys_count): (u64, u32, u32, u64, u32) = match sc {
            0 => (1, 1, 1, 1, 0),
            1 => (1u64 << 32, 1, 1, 1, 0),
            2 => (0, r.next_u32(), 1, 0, 0),
            3 => (0, 1, 0, 1, 0),
            4 => (0, 1, 1, 0, 0),
            5 => (0, 1, 1, 1, 5),
            6 => (0, 1, 1, 1, 0),
            7 => (0, 0x8000_0000, 0x8000_0000, 1, 2),
            8 => (0, 1, 0x8000_0000, 0, 0),
            9 => (0, 1, 1, 1u64 << 33, 1),
            10 => (0, 0x8000_0000, 1, 1, 0),
            _ => (0, 1, 1, 1, 4),
        };
        c.bus.write64(CFG + CFG_REPLAY_V0, replay);
        put32(c, RIDER + RIDER_AUDIO_HUMAN, active);
        put32(c, RIDER + RIDER_AUDIO_LOCAL, amount);
        put32(c, SYS + BOOST_COUNT, sys_count);
        c.g[A0][0] = sx(SYS);
        c.g[A1][0] = sx(RIDER);
        c.g[A2][0] = voice;
        adopt_vbases(c, seed, &BOOST_VBASES);
    }

    // `SSXAudioSystem_PlayBoostEmptySound`: replay early out (and high-word-only nonzero),
    // inactive rider, zero amount, negative active/amount words, human local rider, monitor
    // push counts 0/1.
    fn play_boost_empty_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let sc = seed % 8;
        let init_count = (seed / 8) % 2;
        boost_world(c, r, seed, init_count);
        let (replay, active, amount) = match sc {
            0 => (1u64, 1u32, 1u32),
            1 => (1u64 << 32, 1, 1),
            2 => (0, 0, r.next_u32()),
            3 => (0, 1, 0),
            4 => (0, 1, 1),
            5 => (0, 0x8000_0000, 0x8000_0000),
            6 => (0, 0x8000_0000, 1),
            _ => (0, 1, 0x8000_0000),
        };
        c.bus.write64(CFG + CFG_REPLAY_V0, replay);
        put32(c, RIDER + RIDER_AUDIO_HUMAN, active);
        put32(c, RIDER + RIDER_AUDIO_LOCAL, amount);
        c.g[A0][0] = sx(SYS);
        c.g[A1][0] = sx(RIDER);
        adopt_vbases(c, seed, &BOOST_VBASES);
    }

    // --- Tests. --------------------------------------------------------------------------------

    #[test]
    fn ssx_audio_system_track_sound_boundary() {
        fakes::boundary(a_ssx_audio_system_track_sound, 243, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0029_5628, 0);
            c.pc = 0x0029_5628;
            c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            track_fixture(c, &mut r, seed);
        });
    }

    #[test]
    fn ssx_audio_system_start_boost_sound_boundary() {
        fakes::boundary(a_ssx_audio_system_start_boost_sound, 240, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0029_8d90, 0);
            c.pc = 0x0029_8d90;
            c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            start_boost_fixture(c, &mut r, seed);
        });
    }

    #[test]
    fn ssx_audio_system_play_boost_empty_sound_boundary() {
        fakes::boundary(
            a_ssx_audio_system_play_boost_empty_sound,
            160,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0029_9368, 0);
                c.pc = 0x0029_9368;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                play_boost_empty_fixture(c, &mut r, seed);
            },
        );
    }
}
