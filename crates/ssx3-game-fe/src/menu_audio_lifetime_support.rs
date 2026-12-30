//! Audio lifetime controls over the bank, stream, song and timer guest layouts.
//!
//! Timer destruction has a complete no-read closure. Other unresolved callees
//! retain the actual surviving boundary lanes; their apparent arity is not a
//! proof that callers can discard them. See n13's audio-lifetime audit.

use crate::abi;
use crate::call::{Flow, Unwound, gcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::{A0, V0};
use ssx3_ee_rt::cpu::reg::{GP, RA};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{BANK_MONITOR, STREAM_SYS, read_audio_base, with_audio_base};
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::vbase::vbase;

const BANK_LOADED: u32 = 0;
const BANK_HANDLE: u32 = 4;
const BANK_ALLOCATION: u32 = 8;
const BANK_DATA: u32 = 0x10;
const BANK_DATA_SIZE: u32 = 0x14;
#[cfg(test)]
const STREAMS_ENTRIES: u32 = 8;
const INSTANCE_KIND: u32 = 0;
const INSTANCE_HANDLE: u32 = 4;
#[cfg(test)]
const MONITOR_PAUSED: u32 = 0x8e8;
#[cfg(test)]
const MONITOR_INSTANCES: u32 = 0x8ec;
const INSTANCE_COUNT: u32 = 64;
const INSTANCE_SIZE: u32 = 0xc0;
const MONITOR_TIMERS: u32 = 0x98;
const TIMER_COUNT: u32 = 48;
const TIMER_SIZE: u32 = 0x2c;
#[cfg(test)]
const TIMER_CALLBACK_TAG: u32 = 0xe;
#[cfg(test)]
const TIMER_CALLBACK_VALUE: u32 = 0x10;
const SONG_CONFIG: u32 = 0;
const SONG_BUFFER_ONE: u32 = 0x24;
const SONG_BUFFER_TWO: u32 = 0x28;
const SONG_BANK: u32 = 0x34;
const SONG_FADED: u32 = 0x48;
const CONFIG_EXTRA_TRACKS: u32 = 0x40;
const BANK_MANAGER_SLOT_GP: u32 = 0x6fc;

const BANK_REMOVE: u32 = 0x003b_6300;
const MEMMAN_FREE: u32 = 0x0025_23a8;
const STREAM_BUFFER_STOP: u32 = 0x002a_a408;
const INSTANCE_POLL_FREE: u32 = 0x002a_bb80;
const INSTANCE_SET_PITCH: u32 = 0x002a_be78;
const MIDI_RESUME: u32 = 0x003b_9dc8;
const INSTANCE_PAUSE: u32 = 0x002a_cac8;
const TIMER_KILL: u32 = 0x002a_d940;
const CANCEL_BANK: u32 = 0x0028_a728;
const PATH_STOP_TRACKS: u32 = 0x003d_2a68;
const EA_MEM_FREE: u32 = 0x0031_7e98;
const BUILTIN_DELETE: u32 = 0x0031_7e50;
#[cfg(test)]
const SND_LOCK: u32 = 0x003b_58a0;
const STREAM_HANDLE: u32 = 0x002b_2488;
const STREAM_FADE_VOLUME: u32 = 0x003b_7eb0;
#[cfg(test)]
const SND_UNLOCK: u32 = 0x003b_58d8;

fn field(object: u64, offset: u32) -> u32 {
    (object as u32).wrapping_add(offset)
}

fn legacy_call(c: &mut Cpu, target: u32, arguments: &[u64]) -> Result<u64, Unwound> {
    Ok(icall(c, target, &Args::whole(arguments))?.v0)
}

pub fn unload_bank(c: &mut Cpu, bank: u64) -> Flow {
    if c.lw(field(bank, BANK_LOADED)) == 1 {
        c.sw(field(bank, BANK_LOADED), 0);
        let handle = c.lw(field(bank, BANK_HANDLE));
        legacy_call(c, BANK_REMOVE, &[handle])?;
        let allocation = c.lw(field(bank, BANK_ALLOCATION));
        c.sw(field(bank, BANK_HANDLE), u64::MAX);
        if allocation == 0 {
            let data = c.lw(field(bank, BANK_DATA));
            legacy_call(c, MEMMAN_FREE, &[data])?;
            c.sw(field(bank, BANK_DATA_SIZE), 0);
            c.sw(field(bank, BANK_DATA), 0);
        }
    }
    Ok(())
}

pub fn stop_stream(c: &mut Cpu, streams: u64, index: u32) -> Flow {
    let entries = sx(read_audio_base(c, streams as u32, STREAM_SYS, |a| {
        a.stream_instance
    }));
    let slot = (entries as u32).wrapping_add(index.wrapping_mul(4));
    let stream = c.lw(slot);
    if stream != 0 {
        legacy_call(c, STREAM_BUFFER_STOP, &[stream, sx(slot)])?;
    }
    Ok(())
}

pub fn resume_instance(c: &mut Cpu, instance: u64) -> Flow {
    if legacy_call(c, INSTANCE_POLL_FREE, &[instance])? == 0 {
        legacy_call(c, INSTANCE_SET_PITCH, &[instance, 0x1000])?;
        // `SetPitch` can change the kind and handle of a live instance: read both
        // through a peek, then resume MIDI outside it.
        let (kind, handle) = c.peek_at(&[instance as u32], |c| {
            (
                c.lw(field(instance, INSTANCE_KIND)),
                c.lw(field(instance, INSTANCE_HANDLE)),
            )
        });
        if kind == 2 {
            legacy_call(c, MIDI_RESUME, &[handle])?;
        }
    }
    Ok(())
}

pub fn pause_all(c: &mut Cpu, monitor: u64) -> Flow {
    with_audio_base(c, monitor as u32, BANK_MONITOR, |a| {
        a.bank_monitor_paused = 1
    });
    for index in 0..INSTANCE_COUNT {
        let instances = sx(read_audio_base(c, monitor as u32, BANK_MONITOR, |a| {
            a.bank_monitor_instance
        }));
        let instance = (instances as u32).wrapping_add(index * INSTANCE_SIZE);
        legacy_call(c, INSTANCE_PAUSE, &[sx(instance)])?;
    }
    Ok(())
}

pub fn kill_all_timers(c: &mut Cpu, monitor: u64) -> Flow {
    let first = field(monitor, MONITOR_TIMERS);
    for index in 0..TIMER_COUNT {
        let timer = first.wrapping_add(index * TIMER_SIZE);
        c.lend_at(&[timer], |c| gcall(c, TIMER_KILL, [timer]))?;
    }
    Ok(())
}

pub fn kill_timers_by_callback(c: &mut Cpu, monitor: u64, callback: u64) -> Flow {
    let first = field(monitor, MONITOR_TIMERS);
    let tag = (callback >> 16) as i16;
    let value = (callback >> 32) as u32;
    for index in 0..TIMER_COUNT {
        let timer = first.wrapping_add(index * TIMER_SIZE);
        let (timer_tag, timer_value) = read_audio_base(c, monitor as u32, BANK_MONITOR, |a| {
            let cb = &a.monitor_instance[index as usize].callback;
            (cb.index, cb.pfn)
        });
        if timer_tag != tag {
            continue;
        }
        let matches = if tag != -1 && timer_value as u16 as i16 == value as i16 {
            true
        } else {
            timer_value == value
        };
        if matches {
            c.lend_at(&[timer], |c| gcall(c, TIMER_KILL, [timer]))?;
        }
    }
    Ok(())
}

pub fn destroy_song(c: &mut Cpu, song: u64, flags: u64, manager_slot: u32) -> Flow {
    let owner = c.lw(manager_slot);
    // The music system's `_vb$10cStreamSys`, then the stream system's `_vb$12cBankManager`.
    let manager = vbase(c, owner as u32);
    let bank = c.lw(field(song, SONG_BANK));
    let queue = sx(vbase(c, manager));
    legacy_call(c, CANCEL_BANK, &[queue, bank])?;
    legacy_call(c, PATH_STOP_TRACKS, &[0x1100_0001])?;
    let config = c.lw(field(song, SONG_CONFIG));
    if (c.lw(field(config, CONFIG_EXTRA_TRACKS)) as i64) > 0 {
        legacy_call(c, PATH_STOP_TRACKS, &[0x1100_0002])?;
    }
    let first = c.lw(field(song, SONG_BUFFER_ONE));
    if first != 0 {
        legacy_call(c, EA_MEM_FREE, &[first])?;
    }
    let second = c.lw(field(song, SONG_BUFFER_TWO));
    if second != 0 {
        legacy_call(c, EA_MEM_FREE, &[second])?;
    }
    if flags & 1 != 0 {
        legacy_call(c, BUILTIN_DELETE, &[song])?;
    }
    Ok(())
}

/// Held prototype: its passing boundary does not close the omitted lock/unlock lanes.
pub fn fade_out_song(c: &mut Cpu, song: u64, seconds: FpuF32) -> Flow {
    crate::audio_lock_support::call_lock_adapter(c)?;
    let stream = legacy_call(c, STREAM_HANDLE, &[song])?;
    if (stream as i64) >= 0 {
        let milliseconds = (seconds * FpuF32::from_f32(1000.0)).to_i32();
        legacy_call(c, STREAM_FADE_VOLUME, &[stream, sx(milliseconds as u32), 0])?;
    }
    crate::audio_lock_support::call_unlock_adapter(c)?;
    c.sw(field(song, SONG_FADED), 1);
    Ok(())
}

fn unload_bank_adapter(c: &mut Cpu) {
    adapt(c, unload_bank_adapter_entry)
}

fn unload_bank_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    let object = a.d(0);
    unload_bank(c, object)?;
    Ok(Out::VOID)
}

fn resume_instance_adapter(c: &mut Cpu) {
    adapt(c, resume_instance_adapter_entry)
}

fn resume_instance_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    let object = a.d(0);
    resume_instance(c, object)?;
    Ok(Out::VOID)
}

fn pause_all_adapter(c: &mut Cpu) {
    adapt(c, pause_all_adapter_entry)
}

fn pause_all_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    let object = a.d(0);
    pause_all(c, object)?;
    Ok(Out::VOID)
}

fn kill_all_timers_adapter(c: &mut Cpu) {
    adapt(c, kill_all_timers_adapter_entry)
}

fn kill_all_timers_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    let object = a.d(0);
    kill_all_timers(c, object)?;
    Ok(Out::VOID)
}

fn stop_stream_adapter(c: &mut Cpu) {
    adapt(c, stop_stream_adapter_entry)
}

fn stop_stream_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    let streams = a.d(0);
    let index = a.w(1);
    stop_stream(c, streams, index)?;
    Ok(Out::VOID)
}

fn kill_timers_by_callback_adapter(c: &mut Cpu) {
    adapt(c, kill_timers_by_callback_adapter_entry)
}

fn kill_timers_by_callback_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    let monitor = a.d(0);
    let callback = a.d(1);
    kill_timers_by_callback(c, monitor, callback)?;
    Ok(Out::VOID)
}

fn destroy_song_adapter(c: &mut Cpu) {
    let return_address = c.g[RA][0];
    let song = abi::arg64(c, 0);
    let flags = abi::arg64(c, 1);
    let manager_slot = (c.g[GP][0] as u32).wrapping_add(BANK_MANAGER_SLOT_GP);
    if destroy_song(c, song, flags, manager_slot).is_ok() {
        c.g[RA][0] = return_address;
        abi::ret(c);
    }
}

#[cfg(test)]
fn fade_out_song_adapter(c: &mut Cpu) {
    let return_address = c.g[RA][0];
    let song = abi::arg64(c, 0);
    let seconds = FpuF32(c.f[12]);
    if fade_out_song(c, song, seconds).is_ok() {
        c.g[RA][0] = return_address;
        abi::ret(c);
    }
}

/// SndBank_Unload called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_unload_bank_adapter(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028b528;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(unload_bank_adapter)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let return_address = c.g[RA][0];
        let object = ssx3_ee_rt::cpu::sx(x0);
        if unload_bank(c, object).is_ok() {
            c.g[RA][0] = return_address;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// StreamArray_Stop called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stop_stream_adapter(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002aae40;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(stop_stream_adapter)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [ssx3_ee_rt::cpu::sx(x0), x1 as u64, 0, 0, 0, 0, 0, 0],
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
        let return_address = c.g[RA][0];
        let streams = ssx3_ee_rt::cpu::sx(x0);
        let index = x1;
        if stop_stream(c, streams, index).is_ok() {
            c.g[RA][0] = return_address;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BankMonitor_KillAllTimers called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_kill_all_timers_adapter(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002adda0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(kill_all_timers_adapter)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let return_address = c.g[RA][0];
        let object = ssx3_ee_rt::cpu::sx(x0);
        if kill_all_timers(c, object).is_ok() {
            c.g[RA][0] = return_address;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SongInstance_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_destroy_song_adapter(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b1f78;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(destroy_song_adapter)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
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
        let return_address = c.g[RA][0];
        let song = ssx3_ee_rt::cpu::sx(x0);
        let flags = ssx3_ee_rt::cpu::sx(x1);
        let manager_slot = (c.g[GP][0] as u32).wrapping_add(BANK_MANAGER_SLOT_GP);
        if destroy_song(c, song, flags, manager_slot).is_ok() {
            c.g[RA][0] = return_address;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0028_b528, unload_bank_adapter, "SndBank_Unload"),
    (0x002a_ae40, stop_stream_adapter, "StreamArray_Stop"),
    (
        0x002a_cb30,
        resume_instance_adapter,
        "BankMonitorInstance_Resume",
    ),
    (0x002a_d2a8, pause_all_adapter, "BankMonitor_PauseAll"),
    (
        0x002a_dda0,
        kill_all_timers_adapter,
        "BankMonitor_KillAllTimers",
    ),
    (
        0x002a_dde0,
        kill_timers_by_callback_adapter,
        "BankMonitor_KillTimersByCallback",
    ),
    (0x002b_1f78, destroy_song_adapter, "SongInstance_dtor"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, DATA, fakes};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T0, T1, T2, T3};

    const GATE: u32 = DATA + 0x3f250;
    const MAGIC: u32 = 0x6e13_0016;
    const BASE: u32 = DATA + 0x5a0000;
    const COUNT: u32 = BASE;
    const EXPECTED: u32 = BASE + 4;
    const UNWIND_AT: u32 = BASE + 8;
    const MUTATE: u32 = BASE + 12;
    const OUTCOME: u32 = BASE + 16;
    const UNWIND_PC: u32 = BASE + 20;
    const POLL_RESULT: u32 = BASE + 24;
    const HANDLE_RESULT: u32 = BASE + 32;
    const NEW_KIND: u32 = BASE + 40;
    const NEW_ALLOCATION: u32 = BASE + 44;
    const JOURNAL: u32 = BASE + 0x1000;
    const BANK: u32 = BASE + 0x4000;
    const STREAMS: u32 = BASE + 0x4100;
    const ENTRIES: u32 = BASE + 0x4200;
    const STREAM: u32 = BASE + 0x4300;
    const INSTANCE: u32 = BASE + 0x4400;
    const MONITOR: u32 = BASE + 0x5000;
    const VOICES_ONE: u32 = BASE + 0x6000;
    const VOICES_TWO: u32 = BASE + 0x9000;
    const SONG: u32 = BASE + 0xc000;
    const CONFIG_ONE: u32 = BASE + 0xc100;
    const CONFIG_TWO: u32 = BASE + 0xc200;
    const OWNER: u32 = BASE + 0xc300;
    const MANAGER: u32 = BASE + 0xc400;
    const QUEUE: u32 = BASE + 0xc500;
    const BUFFER_ONE: u32 = BASE + 0xd000;
    const BUFFER_TWO: u32 = BASE + 0xd100;
    const BUFFER_THREE: u32 = BASE + 0xd200;

    fn wide(seed: u32, low: u32) -> u64 {
        u64::from(low) | [0, 0x1234_5678_0000_0000, 0xffff_ffff_0000_0000][(seed % 3) as usize]
    }

    fn record(c: &mut Cpu, target: u32, arguments: usize) -> (u64, u32) {
        let first = c.g[A0][0];
        let index = c.bus.read32(COUNT);
        assert!(index < INSTANCE_COUNT, "bounded audio-lifetime journal");
        c.bus.write32(COUNT, index + 1);
        let at = JOURNAL + index * 0x60;
        c.bus.write32(at, target);
        let mut hash = fakes::mix(u64::from(target) ^ u64::from(index) << 32);
        for i in 0..arguments {
            let argument = c.g[A0 + i][0];
            c.bus.write64(at + 8 + i as u32 * 8, argument);
            hash = fakes::mix(hash ^ argument.rotate_left(i as u32 * 7));
        }
        if target == CANCEL_BANK {
            // The assigned body's fast path forwards these entry lanes
            // to FinishCurrent, where the refreshed scanner reports READ.
            for (i, reg) in [T1, T2].into_iter().enumerate() {
                let argument = c.g[reg][0];
                c.bus.write64(at + 0x20 + i as u32 * 8, argument);
                hash = fakes::mix(hash ^ argument.rotate_left(i as u32 * 5));
            }
        }
        if target == PATH_STOP_TRACKS {
            // The refreshed scanner reports reads of a1 and t0-t3 in
            // this still-legacy path. Retain them, including all 64 bits.
            for (i, reg) in [A1, T0, T1, T2, T3].into_iter().enumerate() {
                let argument = c.g[reg][0];
                c.bus.write64(at + 0x20 + i as u32 * 8, argument);
                hash = fakes::mix(hash ^ argument.rotate_left(i as u32 * 5));
            }
        }
        fakes::fake_call(c, target);
        // Native BankRemove(-1) with zero bank slots returns without making
        // a gcall. Its caller's lanes really can survive to MEMMAN_FREE.
        let empty_remove = target == BANK_REMOVE && first == u64::MAX;
        if !empty_remove {
            for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
                c.g[reg][0] = fakes::mix(hash ^ i as u64);
            }
            for i in 0..4 {
                c.f[12 + i] = fakes::mix(hash ^ (i + 8) as u64) as u32;
            }
        }
        c.g[V0][0] = match target {
            INSTANCE_POLL_FREE => c.bus.read64(POLL_RESULT),
            STREAM_HANDLE => c.bus.read64(HANDLE_RESULT),
            BANK_REMOVE if empty_remove => 0,
            _ => hash,
        };
        if index == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | index << 4;
        }
        (first, index)
    }

    fn mutate(c: &mut Cpu, target: u32, first: u64, index: u32) {
        if c.bus.read32(MUTATE) == 0 {
            return;
        }
        match target {
            BANK_REMOVE => {
                assert_eq!(c.bus.read32(BANK + BANK_LOADED), 0);
                c.bus.write32(BANK + BANK_LOADED, 7);
                let allocation = c.bus.read32(NEW_ALLOCATION);
                c.bus.write32(BANK + BANK_ALLOCATION, allocation);
                c.bus.write32(BANK + BANK_HANDLE, 123);
                c.bus.write32(BANK + BANK_DATA, BUFFER_TWO);
            }
            MEMMAN_FREE => {
                assert_eq!(c.bus.read32(BANK + BANK_HANDLE), u32::MAX);
                c.bus.write32(BANK + BANK_DATA, BUFFER_THREE);
                c.bus.write32(BANK + BANK_DATA_SIZE, 0x8765);
            }
            STREAM_BUFFER_STOP => {
                c.bus.write32(STREAMS + STREAMS_ENTRIES, ENTRIES + 0x40);
                c.bus.write32(first as u32 + 0x20, index + 7);
            }
            INSTANCE_POLL_FREE => {
                // Only the live value on the typed side, only RAM on the generated.
                if let Some(obj) =
                    c.live_object::<ssx3_game_sound::sound_state::BankMonitorInstance>(INSTANCE)
                {
                    obj.kind = 9;
                    obj.handle = 0x8000_0055;
                } else {
                    c.bus.write32(INSTANCE + INSTANCE_KIND, 9);
                    c.bus.write32(INSTANCE + INSTANCE_HANDLE, 0x8000_0055);
                }
            }
            INSTANCE_SET_PITCH => {
                let kind = c.bus.read32(NEW_KIND);
                // A callee storing into the instance changes the typed instance when
                // one is live, and only RAM otherwise (the generated side).
                if let Some(obj) =
                    c.live_object::<ssx3_game_sound::sound_state::BankMonitorInstance>(INSTANCE)
                {
                    obj.kind = kind;
                    obj.handle = 0x8000_0066;
                } else {
                    c.bus.write32(INSTANCE + INSTANCE_KIND, kind);
                    c.bus.write32(INSTANCE + INSTANCE_HANDLE, 0x8000_0066);
                }
            }
            INSTANCE_PAUSE => {
                assert_eq!(
                    c.bus.read32(MONITOR + MONITOR_PAUSED),
                    if index == 0 { 1 } else { index + 6 }
                );
                c.bus.write32(MONITOR + MONITOR_PAUSED, index + 7);
                let voices = if index % 2 == 0 {
                    VOICES_TWO
                } else {
                    VOICES_ONE
                };
                c.bus.write32(MONITOR + MONITOR_INSTANCES, voices);
                c.bus.write32(first as u32 + 0x14, index ^ 0xabcdef);
            }
            TIMER_KILL => {
                let timer = first as u32;
                c.bus.write32(timer, 0);
                if timer < MONITOR + MONITOR_TIMERS + (TIMER_COUNT - 1) * TIMER_SIZE {
                    let tag = c.lh(timer + TIMER_CALLBACK_TAG) as u16;
                    let value = c.bus.read32(timer + TIMER_CALLBACK_VALUE);
                    c.bus.write16(timer + TIMER_SIZE + TIMER_CALLBACK_TAG, tag);
                    c.bus
                        .write32(timer + TIMER_SIZE + TIMER_CALLBACK_VALUE, value);
                }
            }
            CANCEL_BANK => {
                c.bus.write32(SONG + SONG_CONFIG, CONFIG_TWO);
                c.bus.write32(SONG + SONG_BUFFER_ONE, BUFFER_TWO);
            }
            PATH_STOP_TRACKS => {
                if first == 0x1100_0001 {
                    c.bus.write32(SONG + SONG_CONFIG, CONFIG_TWO);
                    c.bus.write32(SONG + SONG_BUFFER_TWO, BUFFER_THREE);
                }
            }
            EA_MEM_FREE => {
                c.bus.write32(SONG + SONG_BUFFER_TWO, BUFFER_THREE);
            }
            SND_LOCK => c.bus.write32(SONG + SONG_FADED, 0x1234),
            STREAM_FADE_VOLUME => c.bus.write32(SONG + SONG_FADED, 0x5678),
            SND_UNLOCK => c.bus.write32(SONG + SONG_FADED, 0x9abc),
            _ => {}
        }
    }

    macro_rules! fake {
        ($fake:ident, $previous:ident, $target:expr, $old:path, $arguments:expr) => {
            fn $fake(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fakes::fall_back(c);
                }
                let (first, index) = record(c, $target, $arguments);
                mutate(c, $target, first, index);
            }
        };
    }

    fake!(
        fake_remove,
        PREV_REMOVE,
        BANK_REMOVE,
        ssx3_game_base::difftest::fakes::deleted_body,
        1
    );
    fake!(
        fake_free,
        PREV_FREE,
        MEMMAN_FREE,
        ssx3_game_base::difftest::fakes::deleted_body,
        1
    );
    fake!(
        fake_stream,
        PREV_STREAM,
        STREAM_BUFFER_STOP,
        ssx3_game_base::difftest::fakes::deleted_body,
        1
    );
    fake!(
        fake_poll,
        PREV_POLL,
        INSTANCE_POLL_FREE,
        ssx3_game_base::difftest::fakes::deleted_body,
        1
    );
    fake!(
        fake_pitch,
        PREV_PITCH,
        INSTANCE_SET_PITCH,
        ssx3_game_base::difftest::fakes::deleted_body,
        2
    );
    fake!(
        fake_midi,
        PREV_MIDI,
        MIDI_RESUME,
        ssx3_game_base::difftest::fakes::deleted_body,
        1
    );
    fake!(
        fake_pause,
        PREV_PAUSE,
        INSTANCE_PAUSE,
        ssx3_game_base::difftest::fakes::deleted_body,
        1
    );
    fake!(
        fake_timer,
        PREV_TIMER,
        TIMER_KILL,
        ssx3_game_base::difftest::fakes::deleted_body,
        1
    );
    fake!(
        fake_cancel,
        PREV_CANCEL,
        CANCEL_BANK,
        ssx3_game_base::difftest::fakes::deleted_body,
        2
    );
    fake!(
        fake_tracks,
        PREV_TRACKS,
        PATH_STOP_TRACKS,
        ssx3_game_base::difftest::fakes::deleted_body,
        1
    );
    fake!(
        fake_ea_free,
        PREV_EA_FREE,
        EA_MEM_FREE,
        ssx3_game_base::difftest::fakes::deleted_body,
        1
    );
    fake!(
        fake_delete,
        PREV_DELETE,
        BUILTIN_DELETE,
        ssx3_game_base::difftest::fakes::deleted_body,
        1
    );
    fake!(
        fake_lock,
        PREV_LOCK,
        SND_LOCK,
        ssx3_game_base::difftest::fakes::deleted_body,
        0
    );
    fake!(
        fake_handle,
        PREV_HANDLE,
        STREAM_HANDLE,
        ssx3_game_base::difftest::fakes::deleted_body,
        0
    );
    fake!(
        fake_fade,
        PREV_FADE,
        STREAM_FADE_VOLUME,
        ssx3_game_base::difftest::fakes::deleted_body,
        3
    );
    fake!(
        fake_unlock,
        PREV_UNLOCK,
        SND_UNLOCK,
        ssx3_game_base::difftest::fakes::deleted_body,
        0
    );

    fn setup(c: &mut Cpu, seed: u32, entry: u32, object: u32) {
        difftest::elf_image(c);
        fakes::machine(c, seed, u64::from(MAGIC ^ entry), 0);
        c.pc = entry;
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(COUNT, 0);
        c.bus.write32(EXPECTED, 0);
        c.bus.write32(UNWIND_AT, u32::MAX);
        c.bus.write32(MUTATE, (seed / 3) & 1);
        c.bus.write32(OUTCOME, 0);
        c.bus.write32(UNWIND_PC, 0);
        c.bus.write64(POLL_RESULT, 0);
        c.bus.write64(HANDLE_RESULT, 0);
        c.bus.write32(NEW_KIND, 2);
        c.bus.write32(NEW_ALLOCATION, 0);
        c.g[A0][0] = wide(seed, object);
        for (i, reg) in [A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = wide(seed + i as u32, 0x8172_6345 ^ seed ^ i as u32);
        }
        for i in 0..4 {
            c.f[12 + i] = 0x3f01_2345 ^ seed.rotate_left(i as u32 * 3);
        }
        c.bus.write32(BANK + BANK_LOADED, 1);
        c.bus.write32(BANK + BANK_HANDLE, 7);
        c.bus.write32(BANK + BANK_ALLOCATION, 0);
        c.bus.write32(BANK + BANK_DATA, BUFFER_ONE);
        c.bus.write32(BANK + BANK_DATA_SIZE, 0x900);
        c.bus.write32(STREAMS + STREAMS_ENTRIES, ENTRIES);
        for i in 0..8 {
            c.bus.write32(ENTRIES + i * 4, STREAM);
        }
        c.bus.write32(INSTANCE + INSTANCE_KIND, 2);
        c.bus.write32(INSTANCE + INSTANCE_HANDLE, 0x8000_0044);
        c.bus.write32(MONITOR + MONITOR_PAUSED, 0x9876);
        c.bus.write32(MONITOR + MONITOR_INSTANCES, VOICES_ONE);
        for index in 0..TIMER_COUNT {
            let timer = MONITOR + MONITOR_TIMERS + index * TIMER_SIZE;
            c.bus.write32(timer, index + 1);
            c.bus.write16(timer + TIMER_CALLBACK_TAG, 0x1234);
            c.bus.write32(timer + TIMER_CALLBACK_VALUE, index);
        }
        c.bus.write32(SONG + SONG_CONFIG, CONFIG_ONE);
        c.bus.write32(SONG + SONG_BUFFER_ONE, BUFFER_ONE);
        c.bus.write32(SONG + SONG_BUFFER_TWO, BUFFER_TWO);
        c.bus.write32(SONG + SONG_BANK, 0x8000_0007);
        c.bus.write32(SONG + SONG_FADED, 0);
        c.bus.write32(CONFIG_ONE + CONFIG_EXTRA_TRACKS, 0);
        c.bus.write32(CONFIG_TWO + CONFIG_EXTRA_TRACKS, 1);
        let manager_slot = (c.g[GP][0] as u32).wrapping_add(BANK_MANAGER_SLOT_GP);
        c.bus.write32(manager_slot, OWNER);
        c.bus.write32(OWNER, MANAGER);
        c.bus.write32(MANAGER, QUEUE);

        macro_rules! hook {
            ($shard:ident, $slot:ident, $fake:ident, $previous:ident) => {
                fakes::hook(
                    ssx3_game_base::ports::named(stringify!(ee::$shard::$slot)),
                    $fake,
                );
            };
        }
        hook!(s13, OVERRIDE_003B6300, fake_remove, PREV_REMOVE);
        hook!(s06, OVERRIDE_002523A8, fake_free, PREV_FREE);
        hook!(s08, OVERRIDE_002AA408, fake_stream, PREV_STREAM);
        hook!(s08, OVERRIDE_002ABB80, fake_poll, PREV_POLL);
        hook!(s08, OVERRIDE_002ABE78, fake_pitch, PREV_PITCH);
        hook!(s13, OVERRIDE_003B9DC8, fake_midi, PREV_MIDI);
        hook!(s08, OVERRIDE_002ACAC8, fake_pause, PREV_PAUSE);
        hook!(s08, OVERRIDE_002AD940, fake_timer, PREV_TIMER);
        hook!(s07, OVERRIDE_0028A728, fake_cancel, PREV_CANCEL);
        hook!(s14, OVERRIDE_003D2A68, fake_tracks, PREV_TRACKS);
        hook!(s10, OVERRIDE_00317E98, fake_ea_free, PREV_EA_FREE);
        hook!(s10, OVERRIDE_00317E50, fake_delete, PREV_DELETE);
        hook!(s13, OVERRIDE_003B58A0, fake_lock, PREV_LOCK);
        hook!(s08, OVERRIDE_002B2488, fake_handle, PREV_HANDLE);
        hook!(s13, OVERRIDE_003B7EB0, fake_fade, PREV_FADE);
        hook!(s13, OVERRIDE_003B58D8, fake_unlock, PREV_UNLOCK);
    }

    fn expect(c: &mut Cpu, total: u32) {
        let unwind = c.bus.read32(UNWIND_AT);
        c.bus.write32(EXPECTED, total.min(unwind.saturating_add(1)));
    }

    fn finish(c: &mut Cpu, return_address: u32) {
        assert_eq!(c.bus.read32(COUNT), c.bus.read32(EXPECTED));
        c.bus
            .write32(OUTCOME, if c.pc == return_address { 1 } else { 2 });
        if c.pc != return_address {
            c.bus.write32(UNWIND_PC, c.pc);
        }
    }

    macro_rules! oracle {
        ($new:ident, $adapter:ident) => {
            fn $new(c: &mut Cpu) {
                let return_address = c.g[RA][0] as u32;
                $adapter(c);
                finish(c, return_address);
            }
        };
    }

    oracle!(new_bank, unload_bank_adapter);

    #[test]
    fn unload_bank_boundary() {
        // Not loaded, already unloaded, each owner, callback changes to
        // allocation/data/loaded state, and both unwind sites.
        fakes::boundary_mapped(
            new_bank,
            144,
            &|c, seed| {
                setup(c, seed, 0x0028_b528, BANK);
                let loaded = [0, 1, 2, u32::MAX][(seed % 4) as usize];
                let allocation = (seed / 4) % 3;
                let mutate = (seed / 12) & 1 != 0;
                let next_allocation = (seed / 24) & 1;
                c.bus.write32(BANK + BANK_LOADED, loaded);
                c.bus.write32(BANK + BANK_ALLOCATION, allocation);
                c.bus.write32(MUTATE, u32::from(mutate));
                c.bus.write32(NEW_ALLOCATION, next_allocation);
                c.bus.write32(
                    BANK + BANK_HANDLE,
                    [0, 7, u32::MAX][(seed / 4 % 3) as usize],
                );
                c.bus
                    .write32(UNWIND_AT, [u32::MAX, 0, 1][(seed / 48) as usize]);
                let free = if mutate {
                    next_allocation == 0
                } else {
                    allocation == 0
                };
                expect(c, if loaded == 1 { 1 + u32::from(free) } else { 0 });
            },
            fakes::kernel_map,
            &[],
        );
    }

    oracle!(new_stream, stop_stream_adapter);

    #[test]
    fn stop_stream_boundary() {
        // Null/live slots, wrapping indices with noncanonical upper words,
        // callback mutation of the list and stream, and unwind.
        fakes::boundary_mapped(
            new_stream,
            48,
            &|c, seed| {
                setup(c, seed, 0x002a_ae40, STREAMS);
                let index = [0, 1, 7, u32::MAX, 0x4000_0000, 0x8000_0001][(seed % 6) as usize];
                let base = ENTRIES.wrapping_sub(index.wrapping_mul(4));
                c.bus.write32(STREAMS + STREAMS_ENTRIES, base);
                c.g[A1][0] = wide(seed / 6, index);
                let present = seed / 6 % 2 != 0;
                c.bus.write32(ENTRIES, if present { STREAM } else { 0 });
                c.bus
                    .write32(UNWIND_AT, if seed / 12 % 2 == 0 { u32::MAX } else { 0 });
                expect(c, u32::from(present));
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn new_resume(c: &mut Cpu) {
        let return_address = c.g[RA][0] as u32;
        resume_instance_adapter(c);
        finish(c, return_address);
    }

    #[test]
    fn resume_instance_boundary() {
        // Full-width free/nonfree poll, MIDI/non-MIDI kinds changed by the pitch
        // callback, sign-extended handles, and every unwind site.
        fakes::boundary(new_resume, 96, &|c, seed| {
            setup(c, seed, 0x002a_cb30, INSTANCE);
            let free = seed & 1 != 0;
            let kind = [0, 2, 3, 0x8000_0000][(seed / 2 % 4) as usize];
            let mutate = seed / 8 % 2 != 0;
            let next_kind = if seed / 16 % 2 == 0 { 2 } else { 7 };
            let poll = if free {
                [0x8000_0000, 0x0000_0001_0000_0000, 0x8000_0000_0000_0000][(seed / 2 % 3) as usize]
            } else {
                0
            };
            c.bus.write64(POLL_RESULT, poll);
            c.bus.write32(INSTANCE + INSTANCE_KIND, kind);
            // The instance is live with the same kind; RAM's handle disagrees, so
            // only a peek sees the handle the pitch callback leaves.
            let inst = c.object::<ssx3_game_sound::sound_state::BankMonitorInstance>(INSTANCE);
            inst.kind = kind;
            inst.handle = 0x8000_0055;
            c.bus.write32(MUTATE, u32::from(mutate));
            c.bus.write32(NEW_KIND, next_kind);
            c.bus
                .write32(UNWIND_AT, [u32::MAX, 0, 1, 2][(seed / 24) as usize]);
            let midi = if mutate { next_kind == 2 } else { kind == 2 };
            expect(c, if free { 1 } else { 2 + u32::from(midi) });
        });
    }

    oracle!(new_pause, pause_all_adapter);

    #[test]
    fn pause_all_boundary() {
        // All 64 callbacks; root/flag changes after each call; initial,
        // middle and final unwind, without committing later callbacks.
        fakes::boundary(new_pause, 16, &|c, seed| {
            setup(c, seed, 0x002a_d2a8, MONITOR);
            c.bus.write32(MUTATE, (seed / 4) & 1);
            c.bus
                .write32(UNWIND_AT, [u32::MAX, 0, 31, 63][(seed % 4) as usize]);
            expect(c, INSTANCE_COUNT);
        });
    }

    oracle!(new_timers, kill_all_timers_adapter);

    #[test]
    fn kill_all_timers_boundary() {
        // Every one of the 48 ascending slots, callback mutation of later
        // timers, and first/middle/last unwind. No guest timer is a kernel alarm.
        fakes::boundary(new_timers, 16, &|c, seed| {
            setup(c, seed, 0x002a_dda0, MONITOR);
            c.bus.write32(MUTATE, (seed / 4) & 1);
            c.bus
                .write32(UNWIND_AT, [u32::MAX, 0, 23, 47][(seed % 4) as usize]);
            expect(c, TIMER_COUNT);
        });
    }

    oracle!(new_callback, kill_timers_by_callback_adapter);

    #[test]
    fn kill_timers_by_callback_boundary() {
        // No match; regular/signed tags and partial-word values; wildcard
        // full-word matches/mismatches; callback enabling a later timer;
        // first/middle/last unwind and no-call exits.
        fakes::boundary_mapped(
            new_callback,
            96,
            &|c, seed| {
                setup(c, seed, 0x002a_dde0, MONITOR);
                let mode = seed % 6;
                let tag = [0x1234u16, 0x8000, 0xffff, 0xffff, 0x1234, 0x1234][mode as usize];
                let value = 0x89ab_cdefu32;
                let callback = u64::from(value) << 32 | u64::from(tag) << 16 | 0x7654;
                c.g[A1][0] = callback;
                let mutate = seed / 6 % 2 != 0 && mode < 3;
                c.bus.write32(MUTATE, u32::from(mutate));
                for index in 0..TIMER_COUNT {
                    let timer = MONITOR + MONITOR_TIMERS + index * TIMER_SIZE;
                    let matched = mode != 4 && index % 2 == 0;
                    c.bus.write16(
                        timer + TIMER_CALLBACK_TAG,
                        if matched { tag } else { tag ^ 1 },
                    );
                    let stored = match mode {
                        0 | 1 => 0x7654_cdef,
                        2 => value,
                        3 => value ^ 0x10000,
                        5 => value ^ 1,
                        _ => value,
                    };
                    c.bus.write32(timer + TIMER_CALLBACK_VALUE, stored);
                }
                let total = if mode >= 3 {
                    0
                } else if mutate {
                    TIMER_COUNT
                } else {
                    TIMER_COUNT / 2
                };
                c.bus
                    .write32(UNWIND_AT, [u32::MAX, 0, 11, 23][(seed / 24) as usize]);
                expect(c, total);
            },
            fakes::kernel_map,
            &[],
        );
    }

    oracle!(new_song, destroy_song_adapter);

    #[test]
    fn destroy_song_boundary() {
        // Optional track and both buffers independently, full-width this
        // and flags, live config/buffer replacement, each of six unwind sites.
        fakes::boundary(new_song, 224, &|c, seed| {
            setup(c, seed, 0x002b_1f78, SONG);
            let mode = seed % 32;
            let mutate = mode & 16 != 0;
            let extra = mode & 1 != 0;
            let first = mode & 2 != 0;
            let second = mode & 4 != 0;
            let delete = mode & 8 != 0;
            c.bus.write32(MUTATE, u32::from(mutate));
            c.bus.write32(
                CONFIG_ONE + CONFIG_EXTRA_TRACKS,
                if extra { 1 } else { 0x8000_0000 },
            );
            c.bus
                .write32(SONG + SONG_BUFFER_ONE, if first { BUFFER_ONE } else { 0 });
            c.bus
                .write32(SONG + SONG_BUFFER_TWO, if second { BUFFER_TWO } else { 0 });
            c.g[A1][0] = wide(seed / 32, if delete { 3 } else { 2 });
            let unwind = seed / 32;
            c.bus
                .write32(UNWIND_AT, if unwind == 6 { u32::MAX } else { unwind });
            let total = if mutate {
                5 + u32::from(delete)
            } else {
                2 + u32::from(extra) + u32::from(first) + u32::from(second) + u32::from(delete)
            };
            expect(c, total);
            // Every mode with alternate unwind sites: the virtual-base words typed, their
            // blocks wrong.
            if (seed + unwind) % 2 == 1 {
                for at in [OWNER, MANAGER] {
                    difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, at);
                }
            }
        });
    }

    oracle!(new_fade, fade_out_song_adapter);

    #[test]
    fn fade_out_song_boundary() {
        // Signed-wide valid/invalid handles; PS2 multiply/truncate for
        // fractional, negative, denormal and saturating durations; callbacks
        // mutating the faded flag; all four unwind sites.
        fakes::boundary(new_fade, 180, &|c, seed| {
            setup(c, seed, 0x002b_2418, SONG);
            let stream = [
                u64::MAX,
                0,
                0x1234_5678_8000_0000,
                0x8000_0000_0000_0001,
                0x0000_0000_8000_0000,
                7,
            ][(seed % 6) as usize];
            c.bus.write64(HANDLE_RESULT, stream);
            c.f[12] = [
                0,
                0x8000_0000,
                0x3eaa_aaab,
                0xbf80_0000,
                0x0000_0001,
                0x7f80_0000,
            ][(seed / 6 % 6) as usize];
            c.bus
                .write32(UNWIND_AT, [u32::MAX, 0, 1, 2, 3][(seed / 36) as usize]);
            expect(c, if (stream as i64) < 0 { 3 } else { 4 });
        });
    }
}
