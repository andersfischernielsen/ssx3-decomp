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
use crate::call::{call_ptr, gcall, Unwound, JOB_RA};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BANK_MONITOR_STOP_HANDLE: u32 = 0x002a_d5f0;
const BANK_MONITOR_KILL_TIMERS_BY_CALLBACK: u32 = 0x002a_dde0;
const SSX_AUDIO_SYSTEM_IS_REPLAY_PLAYING: u32 = 0x0028_8ae0;
const SSX_AUDIO_SYSTEM_GET_CHANNEL_GAIN_PTR: u32 = 0x0028_7968;
const AUDIO_PLAY_PUSHED_SOUND: u32 = 0x0029_06b8;
const MEMSET: u32 = 0x0041_6210;

// --- Guest state and offsets. ------------------------------------------------------------------

/// Tracked-sound ring on `SSXAudioSystem` (`+0x597c`): capacity, data pointer, head, tail.
const TS_RING: u32 = 0x597c;
const TS_RING_DATA: u32 = 0x4;
const TS_RING_HEAD: u32 = 0x8;
const TS_RING_TAIL: u32 = 0xc;
/// The stream-array pointer whose first word holds the bank monitor (`+0x118`).
const TS_MGR: u32 = 0x118;
/// The push queue inside the object whose first word `sys` points at (`+0x1d8`).
const TS_BANK_MONITOR: u32 = 0x1d8;

/// `SSXAudioSystem`: the monitored push object (`+0`), the bank/sample tables (`+4`/`+8`), the
/// sound-root pointer (`+0x118`), the boost start handle (`+0x59e0`) and start count (`+0x59e4`).
const AUDIO_SYS_MONITOR: u32 = 0x0;
const AUDIO_SYS_PUSH_BANK: u32 = 0x4;
const AUDIO_SYS_PUSH_SAMPLE: u32 = 0x8;
const AUDIO_SYS_SND_ROOT: u32 = 0x118;
const BOOST_HANDLE: u32 = 0x59e0;
const BOOST_COUNT: u32 = 0x59e4;

/// `Rider`: boost active (`+0x874`) and boost amount (`+0x87c`).
const RIDER_AUDIO_HUMAN: u32 = 0x874;
const RIDER_AUDIO_LOCAL: u32 = 0x87c;

/// The boost timer callback key (`D_004A36A8`, 8 bytes).
const BOOST_TIMER_KEY: u32 = 0x004a_36a8;

/// Push queue (`monitor + 0x1d8`) and the monitor fields beside it: the 24-byte record template
/// (`+0x1dc`), the push count (`+0x1f4`), the inline handle array (`+0x1fc`), the per-entry
/// parameter tables (`queue + 0x34/0x38/0x3c/0x60..0x84`), the record array (`queue + 0x20`)
/// and the channel-gain array (`+0x214`, shared with `queue + 0x3c`).
const MONITOR_PUSH_QUEUE: u32 = 0x1d8;
const MONITOR_PUSH_COUNT: u32 = 0x1f4;
const MONITOR_PUSH_HANDLE: u32 = 0x1fc;
const MONITOR_PUSH_GAINS: u32 = 0x214;
const MONITOR_TEMPLATE_0: u32 = 0x1dc;
const MONITOR_TEMPLATE_1: u32 = 0x1e4;
const MONITOR_TEMPLATE_2: u32 = 0x1ec;
const QUEUE_RECORDS: u32 = 0x20;
const QUEUE_TABLE_34: u32 = 0x34;
const QUEUE_TABLE_38: u32 = 0x38;
const QUEUE_TABLE_3C: u32 = 0x3c;
const QUEUE_SLOTS: u32 = 0x40;
const QUEUE_TABLE_60: u32 = 0x60;
const QUEUE_TABLE_64: u32 = 0x64;
const QUEUE_TABLE_68: u32 = 0x68;
const QUEUE_TABLE_6C: u32 = 0x6c;
const QUEUE_TABLE_70: u32 = 0x70;
const QUEUE_TABLE_74: u32 = 0x74;
const QUEUE_TABLE_78: u32 = 0x78;
const QUEUE_TABLE_7C: u32 = 0x7c;
const QUEUE_TABLE_80: u32 = 0x80;
const QUEUE_TABLE_84: u32 = 0x84;
const PLAY_RECORD_SIZE: u32 = 24;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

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

/// Drop the oldest entry of the tracked-sound ring (6 of the 5-int slots wrap tail at capacity).
fn ring_drop(c: &mut Cpu, ring: u32) {
    let head = c.lw(ring.wrapping_add(TS_RING_HEAD));
    let tail = c.lw(ring.wrapping_add(TS_RING_TAIL));
    if head != tail {
        let next = sx((tail as u32).wrapping_add(1));
        let cap = c.lw(ring);
        c.sw(ring.wrapping_add(TS_RING_TAIL), next);
        if (next as i64) >= (cap as i64) {
            c.sw(ring.wrapping_add(TS_RING_TAIL), 0);
        }
    }
}

/// Push one 32-bit value into the tracked-sound ring: `(head + 1) % cap` (signed 32-bit divide as
/// the old body does) decides "full"; when not full, store at `data[head]` and advance head with
/// the same signed wrap check.
fn ring_push(c: &mut Cpu, ring: u32, value: u32) {
    let head = c.lw(ring.wrapping_add(TS_RING_HEAD));
    let cap = c.lw(ring);
    let n = (head as u32).wrapping_add(1);
    let (_, rem) = div(c, n, cap as u32);
    let next = sx(rem);
    let tail = c.lw(ring.wrapping_add(TS_RING_TAIL));
    if next != tail {
        let head = c.lw(ring.wrapping_add(TS_RING_HEAD));
        let data = c.lw(ring.wrapping_add(TS_RING_DATA));
        let at = sx(((head as u32) << 2).wrapping_add(data as u32));
        c.sw(at as u32, value as u64);
        let head = c.lw(ring.wrapping_add(TS_RING_HEAD));
        let cap = c.lw(ring);
        let next_head = sx((head as u32).wrapping_add(1));
        c.sw(ring.wrapping_add(TS_RING_HEAD), next_head);
        if (next_head as i64) >= (cap as i64) {
            c.sw(ring.wrapping_add(TS_RING_HEAD), 0);
        }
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
    let ring = this.wrapping_add(TS_RING);
    let head = c.lw(ring.wrapping_add(TS_RING_HEAD));
    let cap = c.lw(ring);
    let n = (head as u32).wrapping_add(1);
    let (_, rem) = div(c, n, cap as u32);
    let next_head = sx(rem);
    let tail = c.lw(ring.wrapping_add(TS_RING_TAIL));
    if next_head == tail {
        if head != tail {
            let next = sx((tail as u32).wrapping_add(1));
            c.sw(ring.wrapping_add(TS_RING_TAIL), next);
            if (next as i64) >= (cap as i64) {
                c.sw(ring.wrapping_add(TS_RING_TAIL), 0);
            }
        }
        let mgr = c.lw(this.wrapping_add(TS_MGR));
        let head2 = c.lw(ring.wrapping_add(TS_RING_HEAD));
        let bank_owner = c.lw(mgr as u32);
        let tail2 = c.lw(ring.wrapping_add(TS_RING_TAIL));
        let monitor = (bank_owner as u32).wrapping_add(TS_BANK_MONITOR);
        let handle = if head2 != tail2 {
            let tail3 = c.lw(ring.wrapping_add(TS_RING_TAIL));
            let next2 = sx((tail3 as u32).wrapping_add(1));
            let data = c.lw(ring.wrapping_add(TS_RING_DATA));
            let cap2 = c.lw(ring);
            let at = sx(((tail3 as u32) << 2).wrapping_add(data as u32));
            let handle = c.lw(at as u32);
            c.sw(ring.wrapping_add(TS_RING_TAIL), next2);
            if (next2 as i64) >= (cap2 as i64) {
                c.sw(ring.wrapping_add(TS_RING_TAIL), 0);
            }
            handle
        } else {
            u64::MAX
        };
        c.f[12] = FpuF32::ZERO.0;
        gcall(c, BANK_MONITOR_STOP_HANDLE, [monitor, handle as u32, 1])?;
        ring_drop(c, ring);
        ring_drop(c, ring);
        ring_drop(c, ring);
    }
    ring_push(c, ring, evt);
    ring_push(c, ring, h);
    ring_push(c, ring, t);
    ring_push(c, ring, a);
    ring_push(c, ring, idx);
    Ok(())
}

/// One table entry write of the inline push-and-play sequence: `table[cursor] = value` at
/// `+extra`, with `cursor = monitor->pushCount` re-read each time.
fn boost_store(
    c: &mut Cpu,
    monitor: u32,
    queue: u32,
    base_off: u32,
    shift: u32,
    extra: u32,
    value: u32,
) {
    let count = rd32(c, monitor.wrapping_add(MONITOR_PUSH_COUNT));
    let base = rd32(c, queue.wrapping_add(base_off));
    let at = base
        .wrapping_add(count.wrapping_shl(shift))
        .wrapping_add(extra);
    wr32(c, at, value);
}

/// The inlined `PushPlayParams` + `PlaySound` sequence shared by the boost sounds: bump the push
/// count, copy the 24-byte template into the queue record, fill the tables, zero the slot,
/// look up the channel gain and play the pushed sound (`sys` in `a0`, returning the play handle).
fn boost_push_and_play(c: &mut Cpu, sys: u32, sound: u32) -> R<u32> {
    let monitor = rd32(c, sys.wrapping_add(AUDIO_SYS_MONITOR));
    let queue = monitor.wrapping_add(MONITOR_PUSH_QUEUE);
    let count = rd32(c, monitor.wrapping_add(MONITOR_PUSH_COUNT));
    wr32(
        c,
        monitor.wrapping_add(MONITOR_PUSH_COUNT),
        count.wrapping_add(1),
    );
    let count = rd32(c, monitor.wrapping_add(MONITOR_PUSH_COUNT));
    let records = rd32(c, queue.wrapping_add(QUEUE_RECORDS));
    let record = records.wrapping_add(count.wrapping_mul(PLAY_RECORD_SIZE));
    let w0 = Addr(monitor.wrapping_add(MONITOR_TEMPLATE_0)).read_u64_unaligned(c);
    let w1 = Addr(monitor.wrapping_add(MONITOR_TEMPLATE_1)).read_u64_unaligned(c);
    let w2 = Addr(monitor.wrapping_add(MONITOR_TEMPLATE_2)).read_u64_unaligned(c);
    Addr(record).write_u64_unaligned(c, w0);
    Addr(record.wrapping_add(8)).write_u64_unaligned(c, w1);
    Addr(record.wrapping_add(0x10)).write_u64_unaligned(c, w2);
    let count = rd32(c, monitor.wrapping_add(MONITOR_PUSH_COUNT));
    let at = monitor
        .wrapping_add(count.wrapping_shl(2))
        .wrapping_add(MONITOR_PUSH_HANDLE);
    wr32(c, at, 0);
    boost_store(c, monitor, queue, QUEUE_TABLE_34, 2, 0, 0);
    let count = rd32(c, monitor.wrapping_add(MONITOR_PUSH_COUNT));
    let count2 = rd32(c, monitor.wrapping_add(MONITOR_PUSH_COUNT));
    let records = rd32(c, queue.wrapping_add(QUEUE_RECORDS));
    let priorities = rd32(c, queue.wrapping_add(QUEUE_TABLE_38));
    let src = records.wrapping_add(count2.wrapping_mul(PLAY_RECORD_SIZE));
    let dst = priorities.wrapping_add(count.wrapping_shl(2));
    let first = Addr(src).lb(c);
    wr32(c, dst, first as u32);
    boost_store(c, monitor, queue, QUEUE_TABLE_3C, 2, 0, 0);
    let count = rd32(c, monitor.wrapping_add(MONITOR_PUSH_COUNT));
    let slots = queue
        .wrapping_add(QUEUE_SLOTS)
        .wrapping_add(count.wrapping_shl(3));
    gcall(c, MEMSET, [slots, 0, 8])?;
    boost_store(c, monitor, queue, QUEUE_TABLE_60, 2, 0, 0);
    boost_store(c, monitor, queue, QUEUE_TABLE_64, 2, 0, 0);
    boost_store(c, monitor, queue, QUEUE_TABLE_68, 2, 0, 0);
    boost_store(c, monitor, queue, QUEUE_TABLE_6C, 2, 0, 0);
    boost_store(c, monitor, queue, QUEUE_TABLE_70, 4, 4, 0);
    boost_store(c, monitor, queue, QUEUE_TABLE_70, 4, 0, 0x64);
    boost_store(c, monitor, queue, QUEUE_TABLE_70, 4, 8, 0x5a);
    boost_store(c, monitor, queue, QUEUE_TABLE_70, 4, 0xc, 0x32);
    boost_store(c, monitor, queue, QUEUE_TABLE_74, 2, 0, 0);
    boost_store(c, monitor, queue, QUEUE_TABLE_80, 2, 0, 0);
    boost_store(c, monitor, queue, QUEUE_TABLE_84, 2, 0, 0);
    boost_store(c, monitor, queue, QUEUE_TABLE_78, 2, 0, 0x7f);
    boost_store(c, monitor, queue, QUEUE_TABLE_7C, 2, 0, 1);
    let mon = rd32(c, sys.wrapping_add(AUDIO_SYS_MONITOR));
    let bank_table = rd32(c, sys.wrapping_add(AUDIO_SYS_PUSH_BANK));
    let count = rd32(c, mon.wrapping_add(MONITOR_PUSH_COUNT));
    wr32(c, bank_table.wrapping_add(count.wrapping_shl(2)), 0);
    let mon = rd32(c, sys.wrapping_add(AUDIO_SYS_MONITOR));
    let sample_table = rd32(c, sys.wrapping_add(AUDIO_SYS_PUSH_SAMPLE));
    let count = rd32(c, mon.wrapping_add(MONITOR_PUSH_COUNT));
    wr32(c, sample_table.wrapping_add(count.wrapping_shl(2)), sound);
    let root = rd32(c, sys.wrapping_add(AUDIO_SYS_SND_ROOT));
    let gain = gcall(c, SSX_AUDIO_SYSTEM_GET_CHANNEL_GAIN_PTR, [sys, 9, 0])?;
    let owner = rd32(c, root);
    let count = rd32(c, owner.wrapping_add(MONITOR_PUSH_COUNT));
    let gains = rd32(c, owner.wrapping_add(MONITOR_PUSH_GAINS));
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
    let active = c.lw(rider.wrapping_add(RIDER_AUDIO_HUMAN));
    if active == 0 {
        return Ok(());
    }
    let amount = c.lw(rider.wrapping_add(RIDER_AUDIO_LOCAL));
    if amount == 0 {
        return Ok(());
    }
    let mgr = rd32(c, sys.wrapping_add(AUDIO_SYS_SND_ROOT));
    let key = Addr(BOOST_TIMER_KEY).read_u64_unaligned(c);
    let owner = rd32(c, mgr);
    let monitor = owner.wrapping_add(MONITOR_PUSH_QUEUE);
    call_wide(c, BANK_MONITOR_KILL_TIMERS_BY_CALLBACK, &[sx(monitor), key])?;
    let count = rd32(c, sys.wrapping_add(BOOST_COUNT));
    if count == 0 {
        let handle = boost_push_and_play(c, sys, 0x7a)?;
        Addr(sys.wrapping_add(BOOST_HANDLE)).sw(c, handle as u64);
    }
    if with_voice != 0 {
        boost_push_and_play(c, sys, 0x4a)?;
    }
    let count = sx(rd32(c, sys.wrapping_add(BOOST_COUNT)).wrapping_add(1));
    Addr(sys.wrapping_add(BOOST_COUNT)).sw(c, count);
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
    let active = c.lw(rider.wrapping_add(RIDER_AUDIO_HUMAN));
    if active == 0 {
        return Ok(());
    }
    let amount = c.lw(rider.wrapping_add(RIDER_AUDIO_LOCAL));
    if amount == 0 {
        return Ok(());
    }
    let mgr = rd32(c, sys.wrapping_add(AUDIO_SYS_SND_ROOT));
    let key = Addr(BOOST_TIMER_KEY).read_u64_unaligned(c);
    let owner = rd32(c, mgr);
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

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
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

    // Tracked-sound objects: DATA + 0x20000 .. 0x27200.
    const TRACK_THIS: u32 = DATA + 0x20000;
    const TRACK_MGR: u32 = DATA + 0x26000;
    const TRACK_OWNER: u32 = DATA + 0x26100;
    const TRACK_DATA: u32 = DATA + 0x27004;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    // --- Gated fakes. --------------------------------------------------------------------------

    fn fake_stop_handle(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_stop_handle),
                ssx3_ee::s08::f_002ad5f0__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_kill_timers(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_kill_timers),
                ssx3_ee::s08::f_002adde0__generated,
            );
        }
        put32(c, CFG + CFG_LOG_KILL_A0, c.g[A0][0] as u32);
        c.bus.write64(CFG + CFG_LOG_KILL_A1, c.g[A1][0]);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_is_replay_playing(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_is_replay_playing),
                ssx3_ee::s07::f_00288ae0__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_REPLAY_V0);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_channel_gain(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_channel_gain),
                ssx3_ee::s07::f_00287968__generated,
            );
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
            return fall_back(
                c,
                prev_cell(fake_play_pushed),
                ssx3_ee::s07::f_002906b8__generated,
            );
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
            return fall_back(
                c,
                prev_cell(fake_memset),
                ssx3_ee::s15::f_00416210__generated,
            );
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
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002AD5F0),
                fake_stop_handle,
                prev_cell(fake_stop_handle),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002ADDE0),
                fake_kill_timers,
                prev_cell(fake_kill_timers),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00288AE0),
                fake_is_replay_playing,
                prev_cell(fake_is_replay_playing),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00287968),
                fake_get_channel_gain,
                prev_cell(fake_get_channel_gain),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_002906B8),
                fake_play_pushed,
                prev_cell(fake_play_pushed),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416210),
                fake_memset,
                prev_cell(fake_memset),
            );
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
    }

    // --- Tests. --------------------------------------------------------------------------------

    #[test]
    fn ssx_audio_system_track_sound_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_00295628__generated,
            a_ssx_audio_system_track_sound,
            243,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0029_5628, 0);
                c.pc = 0x0029_5628;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                track_fixture(c, &mut r, seed);
            },
        );
    }

    #[test]
    fn ssx_audio_system_start_boost_sound_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_00298d90__generated,
            a_ssx_audio_system_start_boost_sound,
            240,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0029_8d90, 0);
                c.pc = 0x0029_8d90;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                start_boost_fixture(c, &mut r, seed);
            },
        );
    }

    #[test]
    fn ssx_audio_system_play_boost_empty_sound_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_00299368__generated,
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
