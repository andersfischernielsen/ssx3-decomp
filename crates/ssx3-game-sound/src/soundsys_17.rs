//! `soundsys_17` (sound system): the board takeoff and landing sounds
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-soundsys-17`).
//!
//! `SSXAudioSystem_PlayTakeoffSound` and `SSXAudioSystem_PlayLandingSound` share the
//! inlined play-pushed-sound queue push plus the monitor/root-monitor entry finish.
//! The audio system, rider, bank monitors, root monitor holder and push arrays stay in
//! guest RAM at their addresses and layout because other areas are still
//! register-level; fields are accessed through named offsets. Calls to every other
//! function stay `gcall`s by address, so the call logs match the generated bodies'.
//!
//! Floats: the speed-to-volume multiply and truncation of the takeoff sound and the
//! landing volume comparisons use `FpuF32` (PS2 total order and truncating conversion);
//! the landing volume curve is copied from its `.rodata` address into a scratch frame
//! passed to `Audio_EvalCurve5` and the volume byte goes through the old truncate/clamp
//! sequence.
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers (apart
//! from the 0x30-byte curve scratch of `PlayLandingSound`), stale argument registers
//! left for callees that ignore them, `v0` leftovers of void functions, and the
//! callee-saved `f20` copy of the landing speed argument. Kernel services: none (all
//! calls are game functions).

use crate::abi::arg;
use crate::call::{Unwound, gcall};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const IS_REPLAY_PLAYING: u32 = 0x0028_8ae0;
const FIND_RIDER: u32 = 0x0028_5d98;
const FIND_VIEW_IN_RANGE: u32 = 0x0028_8b40;
const GET_CHANNEL_GAIN_PTR: u32 = 0x0028_7968;
const GET_RIDER_LISTENER_INDEX: u32 = 0x0028_8a20;
const AUDIO_EVAL_CURVE5: u32 = 0x0029_0b58;
const AUDIO_PLAY_PUSHED_SOUND: u32 = 0x0029_06b8;
const GET_SURFACE_SOUND_TYPE: u32 = 0x0029_1710;
const UPDATE_RIDER_AIR_STATE: u32 = 0x0029_4678;
const CROWD_CHEER: u32 = 0x002a_73a8;
const CROWD_STOP: u32 = 0x002a_7438;
const BANK_MONITOR_STOP_HANDLE: u32 = 0x002a_d5f0;
const SND_PLAY_PARAMS_SET_RADIUS_VANISH: u32 = 0x002a_9988;
const SND_LOCK: u32 = 0x003b_58a0;
const SND_HANDLE_IS_DONE: u32 = 0x003b_8ab8;
const SND_UNLOCK: u32 = 0x003b_58d8;
const MEMSET: u32 = 0x0041_6210;
const CBE_GET_BE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;

// --- Guest data. -------------------------------------------------------------------------------

/// The landing volume curve (five key/value doublewords, `.rodata` 0x482d30).
const LANDING_VOLUME_CURVE: u32 = 0x0048_2d30;

/// `SSXAudioSystem`: the monitor (`+0`), push bank/sample arrays (`+4`, `+8`), the
/// sound-root holder (`+0x118`, whose first word is the root monitor), the landing
/// handle (`+0x5fb8`) and the takeoff handle (`+0x5fbc`).
const SYS_MONITOR: u32 = 0x0;
const SYS_PUSH_BANK: u32 = 0x4;
const SYS_PUSH_SAMPLE: u32 = 0x8;
const SYS_ROOT_HOLDER: u32 = 0x118;
const SYS_LANDING_HANDLE: u32 = 0x5fb8;
const SYS_TAKEOFF_HANDLE: u32 = 0x5fbc;

/// `Rider`: controller object (`+0x6c0`), takeoff speed (`+0x75c`), landing speed
/// (`+0x770`), view/listener index (`+0x870`), is-human (`+0x874`), is-local (`+0x87c`)
/// and position (`+0x110`).
const RIDER_SOURCE: u32 = 0x110;
const RIDER_CONTROLLER: u32 = 0x6c0;
const RIDER_TAKEOFF_SPEED: u32 = 0x75c;
const RIDER_LANDING_SPEED: u32 = 0x770;
const RIDER_VIEW: u32 = 0x870;
const RIDER_HUMAN: u32 = 0x874;
const RIDER_LOCAL: u32 = 0x87c;

/// Controller vtable slots: position (`+0x28`) and is-computer (`+0x48`).
const VT_POSITION: u32 = 0x28;
const VT_IS_COMPUTER: u32 = 0x48;

/// The split/network mode byte (`.bss`).
const GAME_MODE_BYTE: u32 = 0x0053_5c11;

/// `BankMonitor` / its push queue (queue at monitor `+0x1d8`): push count (`+0x1f4`),
/// 24-byte record template (`+0x1dc`), inline source table (`+0x1fc`), gains table
/// (`+0x214`), listener table (`+0x23c`) and replay flag/listener tables (`+0x258`,
/// `+0x25c`). Queue pointers: records (`+0x20`), tables 0x34 (`+0x34`), volume 0x38
/// (`+0x38`), gains 0x3c (`+0x3c`), slots (`+0x40`, 8 bytes each), and parameter
/// tables 0x60..0x84.
const MON_QUEUE: u32 = 0x1d8;
const MON_PUSH_COUNT: u32 = 0x1f4;
const MON_TEMPLATE: u32 = 0x1dc;
const MON_SOURCE: u32 = 0x1fc;
const MON_GAINS: u32 = 0x214;
const MON_LISTENERS: u32 = 0x23c;
const MON_REPLAY_FLAG: u32 = 0x258;
const MON_REPLAY_LISTENER: u32 = 0x25c;
const Q_RECORDS: u32 = 0x20;
const Q_TABLE34: u32 = 0x34;
const Q_TABLE38: u32 = 0x38;
const Q_TABLE3C: u32 = 0x3c;
const Q_SLOTS: u32 = 0x40;
const RECORD_SIZE: u32 = 0x18;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Run `f` with a scratch frame of `size` bytes below `sp`; restore `sp` when `f` succeeded.
fn with_stack<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let base = (old as u32).wrapping_sub(size) & !0xf;
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = old;
    }
    r
}

/// `table[count] = value` (or `+extra`) of the inlined play-options push, re-reading the
/// count and table base each time as the old body does.
fn push_table(c: &mut Cpu, monitor: u32, queue: u32, off: u32, shift: u32, extra: u32, value: u32) {
    let count = rd32(c, monitor.wrapping_add(MON_PUSH_COUNT));
    let base = rd32(c, queue.wrapping_add(off));
    wr32(
        c,
        base.wrapping_add(count.wrapping_shl(shift))
            .wrapping_add(extra),
        value,
    );
}

/// The shared inlined level push of `PlayLandingSound` and `PlayTakeoffSound`: create a
/// push-queue record on `monitor`, copy the template, clear the per-entry slots, write the
/// default parameters plus bank 10 and `sample` on the system's push tables, write
/// `volume` on the root monitor's queue, and return `(a0, v0)` of the old body: the
/// root-monitor record pointer and the clamped volume byte.
fn push_played_level(
    c: &mut Cpu,
    sys: u32,
    monitor: u32,
    volume: u32,
    sample: u32,
) -> R<(u32, u32)> {
    let queue = monitor.wrapping_add(MON_QUEUE);
    // count += 1
    let count = rd32(c, monitor.wrapping_add(MON_PUSH_COUNT));
    wr32(
        c,
        monitor.wrapping_add(MON_PUSH_COUNT),
        count.wrapping_add(1),
    );
    let count = rd32(c, monitor.wrapping_add(MON_PUSH_COUNT));
    let records = rd32(c, queue.wrapping_add(Q_RECORDS));
    let record = records.wrapping_add(count.wrapping_mul(RECORD_SIZE));
    // 24-byte template copy (three unaligned doublewords).
    let w0 = Addr(monitor.wrapping_add(MON_TEMPLATE)).read_u64_unaligned(c);
    let w1 = Addr(monitor.wrapping_add(MON_TEMPLATE + 8)).read_u64_unaligned(c);
    let w2 = Addr(monitor.wrapping_add(MON_TEMPLATE + 16)).read_u64_unaligned(c);
    Addr(record).write_u64_unaligned(c, w0);
    Addr(record.wrapping_add(8)).write_u64_unaligned(c, w1);
    Addr(record.wrapping_add(16)).write_u64_unaligned(c, w2);
    // monitor->source[count] = 0
    let count = rd32(c, monitor.wrapping_add(MON_PUSH_COUNT));
    wr32(
        c,
        monitor
            .wrapping_add(MON_SOURCE)
            .wrapping_add(count.wrapping_shl(2)),
        0,
    );
    // table 0x34[count] = 0
    let count = rd32(c, monitor.wrapping_add(MON_PUSH_COUNT));
    let base34 = rd32(c, queue.wrapping_add(Q_TABLE34));
    wr32(c, base34.wrapping_add(count.wrapping_shl(2)), 0);
    // table 0x38[count] = sign-extended first byte of the record
    let count_a3 = rd32(c, monitor.wrapping_add(MON_PUSH_COUNT));
    let count_a0 = rd32(c, monitor.wrapping_add(MON_PUSH_COUNT));
    let rec_base = rd32(c, queue.wrapping_add(Q_RECORDS));
    let base38 = rd32(c, queue.wrapping_add(Q_TABLE38));
    let first = c.lb(rec_base.wrapping_add(count_a0.wrapping_mul(RECORD_SIZE))) as u32;
    wr32(c, base38.wrapping_add(count_a3.wrapping_shl(2)), first);
    // table 0x3c[count] = 0
    let count = rd32(c, monitor.wrapping_add(MON_PUSH_COUNT));
    let base3c = rd32(c, queue.wrapping_add(Q_TABLE3C));
    wr32(c, base3c.wrapping_add(count.wrapping_shl(2)), 0);
    // memset(&queue->slots[count], 0, 8)
    let count = rd32(c, monitor.wrapping_add(MON_PUSH_COUNT));
    let slot = queue
        .wrapping_add(count.wrapping_shl(3))
        .wrapping_add(Q_SLOTS);
    let _ = gcall(c, MEMSET, [slot, 0, 8])?;
    // Default parameters (all zero except the 0x70 entry, 0x78 and 0x7c).
    push_table(c, monitor, queue, 0x60, 2, 0, 0);
    push_table(c, monitor, queue, 0x64, 2, 0, 0);
    push_table(c, monitor, queue, 0x68, 2, 0, 0);
    push_table(c, monitor, queue, 0x6c, 2, 0, 0);
    push_table(c, monitor, queue, 0x70, 4, 4, 0);
    push_table(c, monitor, queue, 0x70, 4, 0, 0x64);
    push_table(c, monitor, queue, 0x70, 4, 8, 0x5a);
    push_table(c, monitor, queue, 0x70, 4, 0xc, 0x32);
    push_table(c, monitor, queue, 0x74, 2, 0, 0);
    push_table(c, monitor, queue, 0x80, 2, 0, 0);
    push_table(c, monitor, queue, 0x84, 2, 0, 0);
    push_table(c, monitor, queue, 0x78, 2, 0, 0x7f);
    push_table(c, monitor, queue, 0x7c, 2, 0, 1);
    // sys->pushBank[count] = 10; sys->pushSample[count] = sample.
    let mon_bank = rd32(c, sys.wrapping_add(SYS_MONITOR));
    let banks = rd32(c, sys.wrapping_add(SYS_PUSH_BANK));
    let count = rd32(c, mon_bank.wrapping_add(MON_PUSH_COUNT));
    wr32(c, banks.wrapping_add(count.wrapping_shl(2)), 10);
    let mon_sample = rd32(c, sys.wrapping_add(SYS_MONITOR));
    let samples = rd32(c, sys.wrapping_add(SYS_PUSH_SAMPLE));
    let count = rd32(c, mon_sample.wrapping_add(MON_PUSH_COUNT));
    wr32(c, samples.wrapping_add(count.wrapping_shl(2)), sample);
    // Root monitor: volume[count] = volume, then clamp the record's volume byte.
    let holder = rd32(c, sys.wrapping_add(SYS_ROOT_HOLDER));
    let root = rd32(c, holder);
    let root_queue = root.wrapping_add(MON_QUEUE);
    let count = rd32(c, root.wrapping_add(MON_PUSH_COUNT));
    let vol_table = rd32(c, root_queue.wrapping_add(Q_TABLE38));
    wr32(c, vol_table.wrapping_add(count.wrapping_shl(2)), volume);
    // Clamp: record pointer from the root monitor's queue.
    let count_a0 = rd32(c, root.wrapping_add(MON_PUSH_COUNT));
    let count_v1 = rd32(c, root_queue.wrapping_add(0x1c));
    let vol_base = rd32(c, root_queue.wrapping_add(Q_TABLE38));
    let rec_off = count_a0.wrapping_mul(RECORD_SIZE);
    let root_records = rd32(c, root_queue.wrapping_add(Q_RECORDS));
    let vol_addr = vol_base.wrapping_add(count_v1.wrapping_shl(2));
    let record_ptr = root_records.wrapping_add(rec_off);
    let byte;
    let first = c.lw(vol_addr) as i64;
    if first < 127 {
        let v = c.lw(vol_addr) as i64;
        if v < 0 {
            byte = 0;
        } else {
            let v2 = c.lw(vol_addr) as i64;
            byte = if v2 < 127 {
                c.lbu(vol_addr) as u32
            } else {
                127
            };
        }
    } else {
        let v2 = c.lw(vol_addr) as i64;
        byte = if v2 < 127 {
            c.lbu(vol_addr) as u32
        } else {
            127
        };
    }
    Ok((record_ptr, byte))
}

// --- SSXAudioSystem_PlayLandingSound (0x2948d0). ----------------------------------------------

/// `void SSXAudioSystem_PlayLandingSound(SSXAudioSystem* sys, Rider* rider, float speed)`
/// (0x2948d0): the board-landing sound. The crowd reacts when this is the rider the
/// crowd follows (`FindRider` on the rider's view, or view 0 in replays): stop for
/// speed <= 0, else cheer size 0/1/2 (speed < 0.25 / < 0.65 / above). Unless the
/// controller is not computer-driven and the rider local, the rider must be within
/// 100 units of a view. Volume comes from the five-key curve at the rider's landing
/// speed (clamped 0..127), the sample from the surface (`type*8+1` local human, `+5`
/// otherwise). The previous landing sound fades unless its channel is gone; a new entry
/// goes on the monitor's push queue (bank 10, gain channel 6, radius 30 / vanish -1,
/// the rider as source and listener; local human in mode 2 outside replays also the
/// replay flag/listener), its clamped volume is stored on the root monitor's record, and
/// `Audio_PlayPushedSound(sys)` is kept at `sys + 0x5fb8`.
pub fn ssx_audio_system_play_landing_sound(
    c: &mut Cpu,
    sys: u32,
    rider: u32,
    speed: FpuF32,
) -> R<()> {
    let _ = gcall(c, IS_REPLAY_PLAYING, [sys])?;
    let mut view: u32 = u32::MAX;
    if c.g[V0][0] == 0 {
        let human = rd32(c, rider.wrapping_add(RIDER_HUMAN));
        let mut local = false;
        if human != 0 {
            let local_word = rd32(c, rider.wrapping_add(RIDER_LOCAL));
            local = local_word != 0;
        }
        if local {
            view = rd32(c, rider.wrapping_add(RIDER_VIEW));
        }
    } else {
        view = 0;
    }

    // FindRider(sys, view) == rider?
    let _ = gcall(c, FIND_RIDER, [sys, view])?;
    if c.g[V0][0] == sx(rider) {
        if speed.le(FpuF32::ZERO) {
            let _ = gcall(c, CROWD_STOP, [sys, view])?;
        } else {
            let size: u32 = if speed.lt(FpuF32(0x3e80_0000)) {
                0
            } else if speed.lt(FpuF32(0x3f26_6666)) {
                1
            } else {
                2
            };
            let _ = gcall(c, CROWD_CHEER, [sys, size, view])?;
        }
    }

    // Range gate. The is-computer slot's vtable pointer is read before its call; the
    // position slot's is read again after it.
    let ctrl_obj = rider.wrapping_add(RIDER_CONTROLLER);
    let vt_is = rd32(c, ctrl_obj);
    let delta_is = c.lh(vt_is.wrapping_add(VT_IS_COMPUTER)) as u32;
    let target_is = rd32(c, vt_is.wrapping_add(VT_IS_COMPUTER + 4));
    let _ = gcall(c, target_is, [ctrl_obj.wrapping_add(delta_is)])?;
    let is_computer = c.g[V0][0] != 0;
    let mut skip_range = false;
    if !is_computer {
        let local = rd32(c, rider.wrapping_add(RIDER_LOCAL));
        if local != 0 {
            skip_range = true;
        }
    }
    if !skip_range {
        let vt_pos = rd32(c, ctrl_obj);
        let delta_pos = c.lh(vt_pos.wrapping_add(VT_POSITION)) as u32;
        let target_pos = rd32(c, vt_pos.wrapping_add(VT_POSITION + 4));
        let _ = gcall(c, target_pos, [ctrl_obj.wrapping_add(delta_pos)])?;
        let pos = c.g[V0][0] as u32;
        c.f[12] = 0x42c8_0000;
        let _ = gcall(c, FIND_VIEW_IN_RANGE, [sys, pos])?;
        if (c.g[V0][0] as i64) < 0 {
            return Ok(());
        }
    }

    // Volume from the landing-speed curve, sample from the surface type.
    let landing_speed = FpuF32(c.lw(rider.wrapping_add(RIDER_LANDING_SPEED)) as u32);
    c.f[12] = landing_speed.0;
    let (volume, sample) = with_stack(c, 0x30, |c, base| -> R<(u32, u32)> {
        for i in 0..5u32 {
            let src = LANDING_VOLUME_CURVE.wrapping_add(8 * i);
            let w = Addr(src).read_u64_unaligned(c);
            Addr(base.wrapping_add(8 * i)).write_u64_unaligned(c, w);
        }
        let _ = gcall(c, AUDIO_EVAL_CURVE5, [base])?;
        let mut vol = FpuF32(c.f[0]).to_i32() as i64;
        if vol >= 128 {
            vol = 127;
        }
        if vol <= -1 {
            vol = 0;
        }
        let human = rd32(c, rider.wrapping_add(RIDER_HUMAN));
        let mut local = false;
        if human != 0 {
            local = rd32(c, rider.wrapping_add(RIDER_LOCAL)) != 0;
        }
        let _ = gcall(c, GET_SURFACE_SOUND_TYPE, [sys, rider])?;
        let surface = c.g[V0][0] as u32;
        let add = if local { 1u32 } else { 5u32 };
        let sample = surface.wrapping_shl(3).wrapping_add(add);
        Ok((vol as u32, sample))
    })?;

    // Fade out the previous landing sound unless its channel is gone.
    let _ = gcall(c, SND_LOCK, [])?;
    let handle = rd32(c, sys.wrapping_add(SYS_LANDING_HANDLE));
    let _ = gcall(c, SND_HANDLE_IS_DONE, [handle])?;
    let gone = c.g[V0][0] != 0;
    let _ = gcall(c, SND_UNLOCK, [])?;
    if !gone {
        let holder = rd32(c, sys.wrapping_add(SYS_ROOT_HOLDER));
        let root = rd32(c, holder);
        let queue = root.wrapping_add(MON_QUEUE);
        let handle2 = rd32(c, sys.wrapping_add(SYS_LANDING_HANDLE));
        c.f[12] = 0;
        let _ = gcall(c, BANK_MONITOR_STOP_HANDLE, [queue, handle2, 1])?;
    }

    // Replay flag: human local rider in mode 2 outside replays.
    let human = rd32(c, rider.wrapping_add(RIDER_HUMAN));
    let mut local = false;
    if human != 0 {
        local = rd32(c, rider.wrapping_add(RIDER_LOCAL)) != 0;
    }
    let mut fp = false;
    let monitor;
    if !local {
        monitor = rd32(c, sys.wrapping_add(SYS_MONITOR));
    } else {
        let _ = gcall(c, CBE_GET_BE, [])?;
        let be = c.g[V0][0] as u32;
        let _ = gcall(c, BE_GET_INTERFACE, [be, 0])?;
        if c.lb(GAME_MODE_BYTE) == 2 {
            let _ = gcall(c, IS_REPLAY_PLAYING, [sys])?;
            fp = c.g[V0][0] == 0;
            monitor = rd32(c, sys.wrapping_add(SYS_MONITOR));
        } else {
            monitor = rd32(c, sys.wrapping_add(SYS_MONITOR));
        }
    }

    let (record_ptr, volume_byte) = push_played_level(c, sys, monitor, volume, sample)?;

    // Finish the entry: store volume byte, gain, source, listener, replay flags, play.
    c.sb(record_ptr, volume_byte as u64);
    let holder = rd32(c, sys.wrapping_add(SYS_ROOT_HOLDER));
    let _ = gcall(c, GET_CHANNEL_GAIN_PTR, [sys, 6, 0])?;
    let gain = c.g[V0][0] as u32;
    let root = rd32(c, holder);
    let count = rd32(c, root.wrapping_add(MON_PUSH_COUNT));
    let gains = rd32(c, root.wrapping_add(MON_GAINS));
    wr32(c, gains.wrapping_add(count.wrapping_shl(2)), gain);
    c.f[13] = 0xbf80_0000;
    c.f[12] = 0x41f0_0000;
    let holder = rd32(c, sys.wrapping_add(SYS_ROOT_HOLDER));
    let root = rd32(c, holder);
    let queue = root.wrapping_add(MON_QUEUE);
    let _ = gcall(c, SND_PLAY_PARAMS_SET_RADIUS_VANISH, [queue])?;
    let holder = rd32(c, sys.wrapping_add(SYS_ROOT_HOLDER));
    let root = rd32(c, holder);
    let count = rd32(c, root.wrapping_add(MON_PUSH_COUNT));
    wr32(
        c,
        root.wrapping_add(MON_SOURCE)
            .wrapping_add(count.wrapping_shl(2)),
        rider.wrapping_add(RIDER_SOURCE),
    );
    let holder = rd32(c, sys.wrapping_add(SYS_ROOT_HOLDER));
    let _ = gcall(c, GET_RIDER_LISTENER_INDEX, [sys, rider])?;
    let listener = c.g[V0][0] as u32;
    let root = rd32(c, holder);
    let count = rd32(c, root.wrapping_add(MON_PUSH_COUNT));
    let listeners = rd32(c, root.wrapping_add(MON_LISTENERS));
    wr32(c, listeners.wrapping_add(count.wrapping_shl(2)), listener);
    if fp {
        let holder = rd32(c, sys.wrapping_add(SYS_ROOT_HOLDER));
        let root = rd32(c, holder);
        let count = rd32(c, root.wrapping_add(MON_PUSH_COUNT));
        let table = rd32(c, root.wrapping_add(MON_REPLAY_FLAG));
        wr32(c, table.wrapping_add(count.wrapping_shl(2)), 1);
        let holder = rd32(c, sys.wrapping_add(SYS_ROOT_HOLDER));
        let root = rd32(c, holder);
        let count = rd32(c, root.wrapping_add(MON_PUSH_COUNT));
        let table = rd32(c, root.wrapping_add(MON_REPLAY_LISTENER));
        let view = rd32(c, rider.wrapping_add(RIDER_VIEW));
        wr32(c, table.wrapping_add(count.wrapping_shl(2)), view);
    }
    let _ = gcall(c, AUDIO_PLAY_PUSHED_SOUND, [sys])?;
    let played = c.g[V0][0] as u32;
    wr32(c, sys.wrapping_add(SYS_LANDING_HANDLE), played);
    Ok(())
}

// --- SSXAudioSystem_PlayTakeoffSound (0x294170). ----------------------------------------------

/// `void SSXAudioSystem_PlayTakeoffSound(SSXAudioSystem* self, Rider* rider)`
/// (0x294170): for the listened-to rider (the replay's view 0 or the local player's
/// view), stop the previous takeoff sound, push a sound level (volume from the speed,
/// clamped 64..127; sample `surface*8+2`; echo 100/90/50; gain and listener of the
/// rider; local players in mode 2 outside replays get the replay flag/listener) and
/// play it, keeping the handle at `self + 0x5fbc`; then update the air state.
pub fn ssxaudio_play_takeoff_sound(c: &mut Cpu, sys: u32, rider: u32) -> R<()> {
    let _ = gcall(c, IS_REPLAY_PLAYING, [sys])?;
    let mut view: u32 = u32::MAX;
    if c.g[V0][0] == 0 {
        let human = rd32(c, rider.wrapping_add(RIDER_HUMAN));
        let mut local = false;
        if human != 0 {
            local = rd32(c, rider.wrapping_add(RIDER_LOCAL)) != 0;
        }
        if local {
            view = rd32(c, rider.wrapping_add(RIDER_VIEW));
        }
    } else {
        view = 0;
    }

    let _ = gcall(c, FIND_RIDER, [sys, view])?;
    let found = c.g[V0][0] == sx(rider);
    if found {
        // Volume: speed * 127, truncated, clamped 64..127.
        let speed = FpuF32(c.lw(rider.wrapping_add(RIDER_TAKEOFF_SPEED)) as u32);
        let prod = speed * FpuF32(0x42fe_0000);
        let v1 = prod.to_i32() as i64;
        let volume: u32 = if v1 >= 127 {
            127
        } else if v1 < 64 {
            64
        } else {
            v1 as u32
        };
        // Stop the previous takeoff sound unless its handle is gone.
        let _ = gcall(c, SND_LOCK, [])?;
        let handle = rd32(c, sys.wrapping_add(SYS_TAKEOFF_HANDLE));
        let _ = gcall(c, SND_HANDLE_IS_DONE, [handle])?;
        let gone = c.g[V0][0] != 0;
        let _ = gcall(c, SND_UNLOCK, [])?;
        if !gone {
            let holder = rd32(c, sys.wrapping_add(SYS_ROOT_HOLDER));
            let root = rd32(c, holder);
            let queue = root.wrapping_add(MON_QUEUE);
            let handle2 = rd32(c, sys.wrapping_add(SYS_TAKEOFF_HANDLE));
            c.f[12] = 0;
            let _ = gcall(c, BANK_MONITOR_STOP_HANDLE, [queue, handle2, 1])?;
        }

        // Replay flag: human local rider in mode 2 outside replays.
        let human = rd32(c, rider.wrapping_add(RIDER_HUMAN));
        let mut local = false;
        if human != 0 {
            local = rd32(c, rider.wrapping_add(RIDER_LOCAL)) != 0;
        }
        let mut fp = false;
        if local {
            let _ = gcall(c, CBE_GET_BE, [])?;
            let be = c.g[V0][0] as u32;
            let _ = gcall(c, BE_GET_INTERFACE, [be, 0])?;
            if c.lb(GAME_MODE_BYTE) == 2 {
                let _ = gcall(c, IS_REPLAY_PLAYING, [sys])?;
                fp = c.g[V0][0] == 0;
            }
        }

        let _ = gcall(c, GET_SURFACE_SOUND_TYPE, [sys, rider])?;
        let surface = c.g[V0][0] as u32;
        let sample = surface.wrapping_shl(3).wrapping_add(2);
        let monitor = rd32(c, sys.wrapping_add(SYS_MONITOR));
        let (record_ptr, volume_byte) = push_played_level(c, sys, monitor, volume, sample)?;

        // Finish the entry: store volume byte, gain, source, listener, replay flags, play.
        c.sb(record_ptr, volume_byte as u64);
        let holder = rd32(c, sys.wrapping_add(SYS_ROOT_HOLDER));
        let _ = gcall(c, GET_CHANNEL_GAIN_PTR, [sys, 6, 0])?;
        let gain = c.g[V0][0] as u32;
        let root = rd32(c, holder);
        let count = rd32(c, root.wrapping_add(MON_PUSH_COUNT));
        let gains = rd32(c, root.wrapping_add(MON_GAINS));
        wr32(c, gains.wrapping_add(count.wrapping_shl(2)), gain);
        let holder = rd32(c, sys.wrapping_add(SYS_ROOT_HOLDER));
        let root = rd32(c, holder);
        let count = rd32(c, root.wrapping_add(MON_PUSH_COUNT));
        wr32(
            c,
            root.wrapping_add(MON_SOURCE)
                .wrapping_add(count.wrapping_shl(2)),
            rider.wrapping_add(RIDER_SOURCE),
        );
        let holder = rd32(c, sys.wrapping_add(SYS_ROOT_HOLDER));
        let _ = gcall(c, GET_RIDER_LISTENER_INDEX, [sys, rider])?;
        let listener = c.g[V0][0] as u32;
        let root = rd32(c, holder);
        let count = rd32(c, root.wrapping_add(MON_PUSH_COUNT));
        let listeners = rd32(c, root.wrapping_add(MON_LISTENERS));
        wr32(c, listeners.wrapping_add(count.wrapping_shl(2)), listener);
        if fp {
            let holder = rd32(c, sys.wrapping_add(SYS_ROOT_HOLDER));
            let root = rd32(c, holder);
            let count = rd32(c, root.wrapping_add(MON_PUSH_COUNT));
            let table = rd32(c, root.wrapping_add(MON_REPLAY_FLAG));
            wr32(c, table.wrapping_add(count.wrapping_shl(2)), 1);
            let holder = rd32(c, sys.wrapping_add(SYS_ROOT_HOLDER));
            let root = rd32(c, holder);
            let count = rd32(c, root.wrapping_add(MON_PUSH_COUNT));
            let table = rd32(c, root.wrapping_add(MON_REPLAY_LISTENER));
            let view = rd32(c, rider.wrapping_add(RIDER_VIEW));
            wr32(c, table.wrapping_add(count.wrapping_shl(2)), view);
        }
        let _ = gcall(c, AUDIO_PLAY_PUSHED_SOUND, [sys])?;
        let played = c.g[V0][0] as u32;
        wr32(c, sys.wrapping_add(SYS_TAKEOFF_HANDLE), played);
    }

    let _ = gcall(c, UPDATE_RIDER_AIR_STATE, [sys, rider])?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ssxaudio_play_takeoff_sound(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssxaudio_play_takeoff_sound(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_ssx_audio_system_play_landing_sound(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_play_landing_sound(c, arg(c, 0), arg(c, 1), FpuF32(c.f[12]));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0029_4170,
        a_ssxaudio_play_takeoff_sound,
        "SSXAudioSystem_PlayTakeoffSound",
    ),
    (
        0x0029_48d0,
        a_ssx_audio_system_play_landing_sound,
        "SSXAudioSystem_PlayLandingSound",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;

    const GATE: u32 = DATA + 0x23e0;
    const MAGIC: u32 = 0x5e20_002f;

    const CFG: u32 = DATA + 0x10000;
    const CFG_IS_REPLAY: u32 = 0x00;
    const CFG_FIND_RIDER: u32 = 0x04;
    const CFG_VIEW_RESULT: u32 = 0x08;
    const CFG_CURVE: u32 = 0x0c;
    const CFG_SURFACE: u32 = 0x10;
    const CFG_HANDLE_DONE: u32 = 0x14;
    const CFG_BE: u32 = 0x18;
    const CFG_IFACE: u32 = 0x1c;
    const CFG_GAIN: u32 = 0x20;
    const CFG_LISTENER: u32 = 0x24;
    const CFG_PLAY: u32 = 0x28;

    const SYS: u32 = DATA + 0x20000;
    const RIDER: u32 = DATA + 0x28000;
    const VT: u32 = DATA + 0x29000;
    const MON: u32 = DATA + 0x2a000;
    const ROOT_MON: u32 = DATA + 0x2b000;
    const HOLDER: u32 = DATA + 0x2c000;
    const PUSH_BANK: u32 = DATA + 0x2d000;
    const PUSH_SAMPLE: u32 = DATA + 0x2d100;
    const TABLES: u32 = DATA + 0x30000;
    const TABLES2: u32 = DATA + 0x33000;

    const RETURN_0: u32 = 0x0014_06c0;
    const GET_SELF: u32 = 0x0014_0ce0;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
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
        };
    }

    gated_fakes! {
        fake_is_replay s07 OVERRIDE_00288AE0 f_00288ae0__generated |c| {
            let v = c.bus.read32(CFG + CFG_IS_REPLAY);
            answer(c, v)
        };
        fake_find_rider s07 OVERRIDE_00285D98 f_00285d98__generated |c| {
            let v = c.bus.read32(CFG + CFG_FIND_RIDER);
            answer(c, v)
        };
        fake_find_view s07 OVERRIDE_00288B40 f_00288b40__generated |c| {
            let v = c.bus.read32(CFG + CFG_VIEW_RESULT);
            answer(c, v)
        };
        fake_curve s07 OVERRIDE_00290B58 f_00290b58__generated |c| {
            let v = c.bus.read32(CFG + CFG_CURVE);
            c.f[0] = v;
            answer(c, 0)
        };
        fake_surface s07 OVERRIDE_00291710 f_00291710__generated |c| {
            let v = c.bus.read32(CFG + CFG_SURFACE);
            answer(c, v)
        };
        fake_gain s07 OVERRIDE_00287968 f_00287968__generated |c| {
            let v = c.bus.read32(CFG + CFG_GAIN);
            answer(c, v)
        };
        fake_listener s07 OVERRIDE_00288A20 f_00288a20__generated |c| {
            let v = c.bus.read32(CFG + CFG_LISTENER);
            answer(c, v)
        };
        fake_play s07 OVERRIDE_002906B8 f_002906b8__generated |c| {
            let v = c.bus.read32(CFG + CFG_PLAY);
            answer(c, v)
        };
        fake_update_air s07 OVERRIDE_00294678 f_00294678__generated |c| {
            answer(c, 0)
        };
        fake_snd_lock s13 OVERRIDE_003B58A0 f_003b58a0__generated |c| {
            answer(c, 0)
        };
        fake_handle_done s13 OVERRIDE_003B8AB8 f_003b8ab8__generated |c| {
            let v = c.bus.read32(CFG + CFG_HANDLE_DONE);
            answer(c, v)
        };
        fake_snd_unlock s13 OVERRIDE_003B58D8 f_003b58d8__generated |c| {
            answer(c, 0)
        };
        fake_memset s15 OVERRIDE_00416210 f_00416210__generated |c| {
            let dest = c.g[A0][0] as u32;
            let val = c.g[A1][0] as u8;
            let count = c.g[A2][0] as u32;
            for i in 0..count {
                c.bus.write8(dest.wrapping_add(i), val);
            }
            answer(c, dest)
        };
        fake_get_be s01 OVERRIDE_0014DC80 f_0014dc80__generated |c| {
            let v = c.bus.read32(CFG + CFG_BE);
            answer(c, v)
        };
        fake_iface s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| {
            let v = c.bus.read32(CFG + CFG_IFACE);
            answer(c, v)
        };
        fake_radius s08 OVERRIDE_002A9988 f_002a9988__generated |c| {
            answer(c, 0)
        };
        fake_stop_handle s08 OVERRIDE_002AD5F0 f_002ad5f0__generated |c| {
            answer(c, 0)
        };
        fake_crowd_stop s08 OVERRIDE_002A7438 f_002a7438__generated |c| {
            answer(c, 0)
        };
        fake_crowd_cheer s08 OVERRIDE_002A73A8 f_002a73a8__generated |c| {
            answer(c, 0)
        };
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s07::OVERRIDE_00288AE0),
                fake_is_replay,
                prev_cell(fake_is_replay),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s07::OVERRIDE_00285D98),
                fake_find_rider,
                prev_cell(fake_find_rider),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s07::OVERRIDE_00288B40),
                fake_find_view,
                prev_cell(fake_find_view),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s07::OVERRIDE_00290B58),
                fake_curve,
                prev_cell(fake_curve),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s07::OVERRIDE_00291710),
                fake_surface,
                prev_cell(fake_surface),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s07::OVERRIDE_00287968),
                fake_gain,
                prev_cell(fake_gain),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s07::OVERRIDE_00288A20),
                fake_listener,
                prev_cell(fake_listener),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s07::OVERRIDE_002906B8),
                fake_play,
                prev_cell(fake_play),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s07::OVERRIDE_00294678),
                fake_update_air,
                prev_cell(fake_update_air),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B58A0),
                fake_snd_lock,
                prev_cell(fake_snd_lock),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B8AB8),
                fake_handle_done,
                prev_cell(fake_handle_done),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B58D8),
                fake_snd_unlock,
                prev_cell(fake_snd_unlock),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416210),
                fake_memset,
                prev_cell(fake_memset),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DC80),
                fake_get_be,
                prev_cell(fake_get_be),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DD58),
                fake_iface,
                prev_cell(fake_iface),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A9988),
                fake_radius,
                prev_cell(fake_radius),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s08::OVERRIDE_002AD5F0),
                fake_stop_handle,
                prev_cell(fake_stop_handle),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A7438),
                fake_crowd_stop,
                prev_cell(fake_crowd_stop),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A73A8),
                fake_crowd_cheer,
                prev_cell(fake_crowd_cheer),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn setup_monitor(c: &mut Cpu, r: &mut Rng, mon: u32, tables: u32, count: u32) {
        fill(c, r, mon, 0x300 / 4);
        put32(c, mon + MON_PUSH_COUNT, count);
        fill(c, r, mon + MON_TEMPLATE, 6);
        let mut next = tables;
        let records = next;
        fill(c, r, records, 0x100 / 4);
        put32(c, mon + MON_QUEUE + Q_RECORDS, records);
        next += 0x100;
        for (off, size) in [
            (0x34u32, 0x40u32),
            (0x38, 0x40),
            (0x3c, 0x40),
            (0x60, 0x40),
            (0x64, 0x40),
            (0x68, 0x40),
            (0x6c, 0x40),
            (0x70, 0x80),
            (0x74, 0x40),
            (0x78, 0x40),
            (0x7c, 0x40),
            (0x80, 0x40),
            (0x84, 0x40),
        ] {
            let table = next;
            fill(c, r, table, size / 4);
            put32(c, mon + MON_QUEUE + off, table);
            next += size;
        }
    }

    fn setup_common(c: &mut Cpu, r: &mut Rng, seed: u32, sys_mon: u32) {
        fill(c, r, SYS, 0x6000 / 4);
        fill(c, r, RIDER, 0x900 / 4);
        fill(c, r, HOLDER, 4);
        fill(c, r, PUSH_BANK, 0x40);
        fill(c, r, PUSH_SAMPLE, 0x40);
        put32(c, SYS + SYS_MONITOR, sys_mon);
        put32(c, SYS + SYS_PUSH_BANK, PUSH_BANK);
        put32(c, SYS + SYS_PUSH_SAMPLE, PUSH_SAMPLE);
        put32(c, SYS + SYS_ROOT_HOLDER, HOLDER);
        let same_root = (r.next_u32() & 1) == 0;
        put32(c, HOLDER, if same_root { MON } else { ROOT_MON });
        let count = r.next_u32() % 3;
        let count2 = r.next_u32() % 3;
        setup_monitor(c, r, MON, TABLES, count);
        setup_monitor(c, r, ROOT_MON, TABLES2, count2);
        put32(c, CFG + CFG_SURFACE, r.next_u32());
        put32(c, CFG + CFG_BE, DATA + 0x2e000);
        put32(c, CFG + CFG_IFACE, DATA + 0x2e100);
        put32(c, CFG + CFG_GAIN, r.next_u32());
        put32(c, CFG + CFG_LISTENER, r.next_u32());
        put32(c, CFG + CFG_PLAY, r.next_u32());
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
    }

    // --- PlayLandingSound boundary. ------------------------------------------------------------

    // Branches: replay (view 0) / live; live human/local (view from the rider, view -1 when
    // not human or not local, including a negative local word); FindRider == rider or not;
    // speed <= 0 / < 0.25 / < 0.65 / above (and edge floats); controller is-computer
    // true/false with local bypass and negative/positive position-vtable deltas; view
    // result rejected or accepted; curve result negative / 0..126 / >=127 (clamp paths and
    // lbu); local-human sample offset 1 vs 5; previous handle gone or still playing;
    // human-local replay check with mode byte 2 or not, IsReplayPlaying 0/1, and replay
    // flag true/false; sys monitor vs root monitor the same or different with counts 0..2;
    // parameter/volume/source/listener/replay-flag tables and the play handle store.
    #[test]
    fn ssx_audio_system_play_landing_sound_boundary() {
        fakes::boundary(
            ssx3_ee::s07::f_002948d0__generated,
            a_ssx_audio_system_play_landing_sound,
            512,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x2948d0, 0);
                c.pc = 0x0029_48d0;
                arm(c);
                setup_common(c, &mut r, seed, MON);
                // The curve and the 0.65 .lit4 threshold the generated body reads.
                for (i, v) in [0.0f32, 10.0, 20.0, 30.0, 40.0, 50.0, 60.0, 70.0, 80.0, 90.0]
                    .into_iter()
                    .enumerate()
                {
                    put32(c, LANDING_VOLUME_CURVE + 4 * i as u32, v.to_bits());
                }
                put32(c, GAME_GP - 0x45a4, 0.65f32.to_bits());
                // Controller vtable slots IS_COMPUTER (+0x48) and POSITION (+0x28).
                fill(c, &mut r, VT, 0x100 / 4);
                put32(c, RIDER + RIDER_CONTROLLER, VT);
                let is_target = if (r.next_u32() & 1) == 0 {
                    RETURN_0
                } else {
                    GET_SELF
                };
                let pos_target = if (r.next_u32() & 1) == 0 {
                    GET_SELF
                } else {
                    RETURN_0
                };
                let delta_is = (((r.next_u32() % 5) as i16) - 2) * 4;
                let delta_pos = (((r.next_u32() % 5) as i16) - 2) * 4;
                c.bus.write16(VT + VT_IS_COMPUTER, delta_is as u16);
                put32(c, VT + VT_IS_COMPUTER + 4, is_target);
                c.bus.write16(VT + VT_POSITION, delta_pos as u16);
                put32(c, VT + VT_POSITION + 4, pos_target);
                // Rider fields: seed bits 0..4 are replay / human / local(2) / found, bits
                // 5..7 select the speed and bit 8 switches to an edge float.
                let human = ((seed >> 1) & 1) as u32;
                let local = match (seed >> 2) & 3 {
                    0 => 0,
                    1 => 1,
                    2 => 0xffff_ffff,
                    _ => 0,
                };
                put32(c, RIDER + RIDER_HUMAN, human);
                put32(c, RIDER + RIDER_LOCAL, local);
                put32(c, RIDER + RIDER_VIEW, r.next_u32() % 5);
                put32(c, RIDER + RIDER_LANDING_SPEED, r.next_u32());
                // Scripted fake results.
                put32(c, CFG + CFG_IS_REPLAY, if (seed & 1) != 0 { 1 } else { 0 });
                put32(
                    c,
                    CFG + CFG_FIND_RIDER,
                    if ((seed >> 4) & 1) != 0 { RIDER } else { 0 },
                );
                put32(
                    c,
                    CFG + CFG_VIEW_RESULT,
                    match r.next_u32() & 3 {
                        0 => 0,
                        1 => 1,
                        2 => 0xffff_ffff,
                        _ => 0x8000_0000,
                    },
                );
                put32(
                    c,
                    CFG + CFG_CURVE,
                    match r.next_u32() & 7 {
                        0 => (-5.0f32).to_bits(),
                        1 => 0.0f32.to_bits(),
                        2 => 50.0f32.to_bits(),
                        3 => 126.9f32.to_bits(),
                        4 => 127.0f32.to_bits(),
                        5 => 128.0f32.to_bits(),
                        6 => 1000.0f32.to_bits(),
                        _ => 1.0e20f32.to_bits(),
                    },
                );
                put32(
                    c,
                    CFG + CFG_HANDLE_DONE,
                    match r.next_u32() & 3 {
                        0 => 0,
                        1 => 1,
                        2 => 0xffff_ffff,
                        _ => 0x8000_0000,
                    },
                );
                let mode = if (r.next_u32() & 1) == 0 { 2 } else { 1 };
                c.bus.write8(GAME_MODE_BYTE, mode);
                put32(c, SYS + SYS_LANDING_HANDLE, r.next_u32());
                c.f[12] = if (seed & 0x100) != 0 {
                    r.edge_f32()
                } else {
                    match (seed >> 5) & 7 {
                        0 => (-1.0f32).to_bits(),
                        1 => 0.0f32.to_bits(),
                        2 => 0.1f32.to_bits(),
                        3 => 0.2f32.to_bits(),
                        4 => 0.3f32.to_bits(),
                        5 => 0.6f32.to_bits(),
                        6 => 0.7f32.to_bits(),
                        _ => 2.5f32.to_bits(),
                    }
                };
                c.f[13] = r.next_u32();
                c.g[A0][0] = sx(SYS);
                c.g[A1][0] = sx(RIDER);
            },
        );
    }

    // --- PlayTakeoffSound boundary. ------------------------------------------------------------

    // Branches: replay (view 0) / live; live human/local (view from rider or -1); FindRider ==
    // rider or not (early out still updates the air state); speed below / inside / at / above
    // the 64..127 volume clamp; previous handle gone or not (the stop call and the f12 = 0
    // path); human-local network/replay check with mode 2 or not and IsReplayPlaying 0/1
    // (replay flag true/false); surface sample type*8+2; sys monitor vs root monitor same
    // or different with counts 0..2; all tables, the record volume clamp lbu path, source,
    // listener, replay flags and the takeoff handle store.
    #[test]
    fn ssxaudio_play_takeoff_sound_boundary() {
        fakes::boundary(
            ssx3_ee::s07::f_00294170__generated,
            a_ssxaudio_play_takeoff_sound,
            512,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x294170, 0);
                c.pc = 0x0029_4170;
                arm(c);
                setup_common(c, &mut r, seed, MON);
                let human = ((seed >> 1) & 1) as u32;
                let local = match (seed >> 2) & 3 {
                    0 => 0,
                    1 => 1,
                    2 => 0xffff_ffff,
                    _ => 0,
                };
                put32(c, RIDER + RIDER_HUMAN, human);
                put32(c, RIDER + RIDER_LOCAL, local);
                put32(c, RIDER + RIDER_VIEW, r.next_u32() % 5);
                let speed_bits = if (seed & 0x100) != 0 {
                    r.edge_f32()
                } else {
                    match (seed >> 5) & 7 {
                        0 => 0.0f32.to_bits(),
                        1 => 0.4f32.to_bits(),
                        2 => 0.5f32.to_bits(),
                        3 => 0.6f32.to_bits(),
                        4 => 0.8f32.to_bits(),
                        5 => 1.0f32.to_bits(),
                        6 => 2.0f32.to_bits(),
                        _ => (-1.0f32).to_bits(),
                    }
                };
                put32(c, RIDER + RIDER_TAKEOFF_SPEED, speed_bits);
                put32(c, CFG + CFG_IS_REPLAY, if (seed & 1) != 0 { 1 } else { 0 });
                put32(
                    c,
                    CFG + CFG_FIND_RIDER,
                    if ((seed >> 4) & 1) != 0 { RIDER } else { 0 },
                );
                put32(
                    c,
                    CFG + CFG_HANDLE_DONE,
                    match r.next_u32() & 3 {
                        0 => 0,
                        1 => 1,
                        2 => 0xffff_ffff,
                        _ => 0x8000_0000,
                    },
                );
                let mode = if (r.next_u32() & 1) == 0 { 2 } else { 1 };
                c.bus.write8(GAME_MODE_BYTE, mode);
                put32(c, SYS + SYS_TAKEOFF_HANDLE, r.next_u32());
                c.f[12] = r.next_u32() | 1;
                c.f[13] = r.next_u32();
                c.g[A0][0] = sx(SYS);
                c.g[A1][0] = sx(RIDER);
            },
        );
    }
}
