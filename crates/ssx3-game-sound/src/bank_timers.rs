//! The bank monitor's clock work: the 100 Hz tick, the 48 callback timers, and the per-frame
//! walk over the 64 playing sound instances.
//!
//! Timers and instances each hold a C++ pointer to a member function of the audio system
//! (`{ short delta; short index; union { short vptr_offset; void *fn; } }`); `member_target`
//! resolves it. The audio system, the bank monitor, its timers and its instances stay in guest
//! memory at their game addresses, because the rest of the sound code reads them there. Every
//! guest function is called by address.
//!
//! Left out on purpose: cycle charges, stack frames and register saves, event delivery inside the
//! two loops, the `v1`/`f0` leftovers of functions that return nothing there, and the stale
//! argument registers that no callee reads. `v0` is kept on every exit.

use crate::abi::{arg, arg64};
use crate::call::Unwound;
use crate::guest_call::call_words;
use crate::ps2f::FpuF32;
use crate::sound_state::BankMonitorInstance;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{
    BANK_MANAGER, BANK_MONITOR, MemberFn, SsxAudio, read_audio_base, with_audio_base,
};
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

// --- Guest functions called by address. --------------------------------------------------------

const INSTANCE_POLL_FREE: u32 = 0x002a_bb80;
const INSTANCE_UPDATE_3D: u32 = 0x002a_c868;
const UPDATE_BANK_MONITOR_INSTANCE: u32 = 0x002a_b6b0;
const TIMER_UPDATE: u32 = 0x002a_b828;
const TIMER_KILL: u32 = 0x002a_d940;
const TIMER_SET: u32 = 0x002a_d888;
const FIND_FREE_TIMER: u32 = 0x002a_dc30;
const BANK_MONITOR_TICK: u32 = 0x002a_dc10;

// --- Guest state. ------------------------------------------------------------------------------

/// `SSXAudioSystem`: `cMusicSys::_vb$10cStreamSys` (its `cStreamSys`), whose own first word is
/// `cStreamSys::_vb$12cBankManager` (the sound object).
const SYS_SOUND: u32 = SsxAudio::MUSIC_SYS_VBASE;

/// The sound object: its bank monitor, the monitor's stop flag and timers, the pause flag and
/// the instance array.
const SOUND_MONITOR: u32 = 0x1d8;
#[cfg(test)]
const SOUND_TIMERS_STOPPED: u32 = 0x26c;
const SOUND_TIMERS: u32 = 0x270;
#[cfg(test)]
const SOUND_PAUSED: u32 = 0xac0;
#[cfg(test)]
const SOUND_INSTANCES: u32 = 0xac4;

/// `BankMonitorInstance`: record size, count and (for the fixtures) the per-frame callback.
const INSTANCE_SIZE: u32 = 0xc0;
const INSTANCE_COUNT: u32 = 64;
#[cfg(test)]
const INSTANCE_CALLBACK: u32 = 0xa8;

/// `BankMonitor`: the number of timers being added, the timers and the vtable pointer.
#[cfg(test)]
const MONITOR_ADDING: u32 = 0x90;
const MONITOR_TIMERS: u32 = 0x98;
const MONITOR_VTABLE: u32 = 0x8d8;
/// Vtable slot of the monitor's 100 Hz tick.
const SLOT_TICK: u32 = 0x8;

/// A monitor timer: active flag, period and time left in ms, and the callback.
const TIMER_SIZE: u32 = 0x2c;
const TIMER_COUNT: u32 = 48;
const TIMER_ACTIVE: u32 = 0x0;
const TIMER_PERIOD: u32 = 0x4;
const TIMER_LEFT: u32 = 0x8;
const TIMER_CALLBACK: u32 = 0xc;
/// One 100 Hz tick in ms; a timer fires when less than half a tick is left.
const TICK_MS: u32 = 10;
const FIRE_BELOW_MS: i32 = 5;

/// Pointer to a member function: the index half and the function (or vptr offset) word.
const MEMBER_INDEX: u32 = 0x2;
const MEMBER_FUNC: u32 = 0x4;

/// `gp` offset of the global bank monitor pointer.
const GP_MONITOR: u32 = 0x688;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// Return the whole `v0` to the caller at `ra`; after an unwind leave everything as it is.
fn finish(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v0) = r {
        c.g[V0][0] = v0;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The sound object of `sys` (its `cBankManager`), through both virtual-base words: the music
/// system's `cStreamSys`, then that one's bank manager.
fn sound_object(c: &mut Cpu, sys: u32) -> u32 {
    let streams = vbase(c, sys.wrapping_add(SYS_SOUND));
    vbase(c, streams)
}

/// A pointer to a member function as the game stores it: the `this` delta, the index half and
/// the function word (its low half is the vptr offset of a virtual one).
struct Member {
    /// The delta, sign-extended.
    delta: u32,
    /// The index half, sign-extended.
    index: u64,
    /// The function word, sign-extended as the game holds it.
    func: u64,
    /// The low half of the function word, sign-extended.
    vptr_offset: u32,
}

impl Member {
    /// The record at `member` in guest memory.
    fn raw(c: &mut Cpu, member: u32) -> Member {
        let func_at = member.wrapping_add(MEMBER_FUNC);
        Member {
            delta: c.lh(member) as u32,
            index: c.lh(member.wrapping_add(MEMBER_INDEX)),
            func: c.lw(func_at),
            vptr_offset: c.lh(func_at) as u32,
        }
    }

    fn typed(m: &MemberFn) -> Member {
        Member {
            delta: m.delta as i32 as u32,
            index: m.index as i64 as u64,
            func: sx(m.pfn),
            vptr_offset: m.pfn as u16 as i16 as i32 as u32,
        }
    }
}

/// A resolved pointer to a member function.
struct MemberTarget {
    /// The adjusted `this`.
    this: u64,
    /// The function, sign-extended as the game holds it.
    func: u64,
    /// The whole vtable slot of a virtual function.
    slot: Option<u64>,
    /// What was added to the owner, which the game leaves in `v0` for the call.
    delta: u64,
}

/// Resolve the pointer to member `member` for `owner`. Its `index` is the index half: negative
/// for a plain function, otherwise the one-based slot of the vtable at `owner + vptr_offset`.
/// The slot's own delta is added to the pointer's.
fn member_target(c: &mut Cpu, member: &Member, owner: u32) -> MemberTarget {
    let index = member.index;
    let (func, slot) = if (index as i64) < 0 {
        (member.func, None)
    } else {
        // The owner may be the typed audio system: peek the word.
        let at = owner.wrapping_add(member.vptr_offset);
        let table = c.peek_at(&[at], |c| rd32(c, at));
        let slot = c.ld(table.wrapping_add((index as u32) << 3).wrapping_sub(8));
        (((slot as i64) >> 32) as u64, Some(slot))
    };
    let slot_delta = slot.map_or(0, |slot| slot as i16 as u32);
    let delta = member.delta.wrapping_add(slot_delta);
    MemberTarget {
        this: sx(owner.wrapping_add(delta)),
        func,
        slot,
        delta: sx(delta),
    }
}

// --- Timers in the audio system. ---------------------------------------------------------------

/// The first timer of the audio system `sys`.
const SYS_TIMERS: u32 = BANK_MONITOR + MONITOR_TIMERS;

/// The array index of the timer at `timer` when it is one of `sys`'s 48 (any other address is a
/// timer outside the audio system: a fixture's, read as guest bytes).
fn timer_slot(sys: u32, timer: u32) -> Option<usize> {
    let off = timer.wrapping_sub(sys.wrapping_add(SYS_TIMERS));
    (off.is_multiple_of(TIMER_SIZE) && off / TIMER_SIZE < TIMER_COUNT)
        .then_some((off / TIMER_SIZE) as usize)
}

/// One word of a timer.
#[derive(Clone, Copy)]
enum TimerWord {
    Active,
    Period,
    Left,
}

fn timer_word(c: &mut Cpu, sys: u32, timer: u32, word: TimerWord) -> u32 {
    match timer_slot(sys, timer) {
        Some(i) => read_audio_base(c, sys, 0, |a| {
            let t = &a.monitor_instance[i];
            match word {
                TimerWord::Active => t.enabled,
                TimerWord::Period => t.count_reset,
                TimerWord::Left => t.countdown,
            }
        }) as u32,
        None => {
            let at = match word {
                TimerWord::Active => TIMER_ACTIVE,
                TimerWord::Period => TIMER_PERIOD,
                TimerWord::Left => TIMER_LEFT,
            };
            rd32(c, timer.wrapping_add(at))
        }
    }
}

fn set_timer_left(c: &mut Cpu, sys: u32, timer: u32, left: u32) {
    match timer_slot(sys, timer) {
        Some(i) => with_audio_base(c, sys, 0, |a| a.monitor_instance[i].countdown = left as i32),
        None => c.sw(timer.wrapping_add(TIMER_LEFT), sx(left)),
    }
}

/// The callback of a timer.
fn timer_member(c: &mut Cpu, sys: u32, timer: u32) -> Member {
    match timer_slot(sys, timer) {
        Some(i) => {
            let m = read_audio_base(c, sys, 0, |a| a.monitor_instance[i].callback);
            Member::typed(&m)
        }
        None => Member::raw(c, timer.wrapping_add(TIMER_CALLBACK)),
    }
}

// --- Sound instances. --------------------------------------------------------------------------

/// `void SSXAudioSystem_UpdateBankMonitorInstance(BankMonitorInstance* inst, SSXAudioSystem* sys,
/// float dt)` (0x2ab6b0): update one instance. Nothing happens if the instance is free (or has
/// just been freed) or if `dt` is not positive. Otherwise its callback runs, if it has one, as
/// `(sys->*callback)(inst, dt)`, and then its 3D update against the sound object's bank monitor
/// (null without `sys` or sound object).
///
/// `inst` is passed on and `sys` is tested against null as whole registers. Returns the whole
/// `v0` of the last call.
pub fn ssx_audio_system_update_bank_monitor_instance(
    c: &mut Cpu,
    inst: u64,
    sys: u64,
    dt: FpuF32,
) -> R<u64> {
    let free = call_words(c, INSTANCE_POLL_FREE, &[inst])?;
    if free != 0 || !FpuF32::ZERO.lt(dt) {
        return Ok(free);
    }
    let callback = c.read_object::<BankMonitorInstance, _>(inst as u32, |i| i.callback);
    let member = Member::typed(&callback);
    if member.index != 0 {
        let m = member_target(c, &member, sys as u32);
        c.f[12] = dt.0;
        // As in the game, a2 holds the function's address during the call, and v0 the delta.
        c.g[V0][0] = m.delta;
        call_words(c, m.func as u32, &[m.this, inst, m.func])?;
    }
    let mut monitor = 0;
    if sys != 0 {
        let sound = sound_object(c, sys as u32);
        // The update may leave v0 alone. Without `sys` it holds the last call's.
        c.g[V0][0] = sx(sound);
        if sound != 0 {
            monitor = sx(sound.wrapping_add(SOUND_MONITOR));
        }
    }
    c.f[12] = dt.0;
    call_words(c, INSTANCE_UPDATE_3D, &[inst, monitor])
}

/// `void SSXAudioSystem_UpdateBankMonitor(SSXAudioSystem* sys, float dt)` (0x2ab7a0): update all
/// 64 sound instances, with a `dt` of zero while the sound is paused. The instance array is
/// looked up again for each one.
///
/// `sys` is passed on as a whole register. Returns the whole `v0` of the last call.
pub fn ssx_audio_system_update_bank_monitor(c: &mut Cpu, sys: u64, dt: FpuF32) -> R<u64> {
    let sound = sound_object(c, sys as u32);
    let paused = read_audio_base(c, sound, BANK_MANAGER, |a| a.bank_monitor_paused) != 0;
    let dt = if paused { FpuF32::ZERO } else { dt };
    let mut last = 0;
    for i in 0..INSTANCE_COUNT {
        let sound = sound_object(c, sys as u32);
        let instances = read_audio_base(c, sound, BANK_MANAGER, |a| a.bank_monitor_instance);
        let inst = instances.wrapping_add(i * INSTANCE_SIZE);
        c.f[12] = dt.0;
        last = call_words(c, UPDATE_BANK_MONITOR_INSTANCE, &[sx(inst), sys])?;
    }
    Ok(last)
}

// --- Timers. -----------------------------------------------------------------------------------

/// `void BankMonitor_TimerUpdate(BankMonitorTimer* timer, SSXAudioSystem* sys)` (0x2ab828): take
/// one 10 ms tick off an active timer. With less than 5 ms left its callback runs as
/// `(sys->*callback)(timer)`: a nonzero answer (tested as a whole register) kills the timer, zero
/// adds the period to the time left, both read again after the callback.
///
/// `timer` is passed on as a whole register. Returns what is left in `v0`: 0 for an inactive
/// timer, the new time left, or the whole `v0` of the kill.
pub fn bank_monitor_timer_update(c: &mut Cpu, timer: u64, sys: u32) -> R<u64> {
    let t = timer as u32;
    if timer_word(c, sys, t, TimerWord::Active) == 0 {
        return Ok(0);
    }
    let left = timer_word(c, sys, t, TimerWord::Left).wrapping_sub(TICK_MS);
    set_timer_left(c, sys, t, left);
    if left as i32 >= FIRE_BELOW_MS {
        return Ok(sx(left));
    }
    let member = timer_member(c, sys, t);
    let index = member.index;
    let m = member_target(c, &member, sys);
    // As in the game, a2 and a3 hold the index and the function, t0 the vtable slot of a
    // virtual callback (a plain one gets it as it came), and v0 the delta: a callback that
    // sets no result answers with it.
    c.g[V0][0] = m.delta;
    if let Some(slot) = m.slot {
        c.g[T0][0] = slot;
    }
    let done = call_words(c, m.func as u32, &[m.this, timer, index, m.func])?;
    if done != 0 {
        // The kill leaves v0, so the callback's answer is still there after it.
        return call_words(c, TIMER_KILL, &[timer]);
    }
    let left = timer_word(c, sys, t, TimerWord::Left);
    let left = left.wrapping_add(timer_word(c, sys, t, TimerWord::Period));
    set_timer_left(c, sys, t, left);
    Ok(sx(left))
}

/// `void SSXAudioSystem_UpdateTimers(SSXAudioSystem* sys)` (0x2ab8e8): the audio system's 100 Hz
/// tick. Unless the timers are stopped, tick the bank monitor and update its 48 timers; the sound
/// object is looked up again for each one, but the stop flag is read only once.
///
/// `sys` is passed on as a whole register. Returns what is left in `v0`: the stop flag, or the
/// whole `v0` of the last call.
pub fn ssx_audio_system_update_timers(c: &mut Cpu, sys: u64) -> R<u64> {
    let sound = sound_object(c, sys as u32);
    let stopped = read_audio_base(c, sound, BANK_MANAGER, |a| a.monitor_paused) as u32;
    if stopped != 0 {
        return Ok(sx(stopped));
    }
    let monitor = sound.wrapping_add(SOUND_MONITOR);
    let mut last = call_words(c, BANK_MONITOR_TICK, &[sx(monitor)])?;
    for i in 0..TIMER_COUNT {
        let sound = sound_object(c, sys as u32);
        let timer = sound.wrapping_add(SOUND_TIMERS + i * TIMER_SIZE);
        last = call_words(c, TIMER_UPDATE, &[sx(timer), sys])?;
    }
    Ok(last)
}

/// `void BankMonitor_SndTickCallback()` (0x2ad998): the sound library's 100 Hz client. Calls the
/// tick method of the global bank monitor (found through the running job's `gp`), with the
/// monitor itself in `a1`. Returns the method's whole `v0`.
pub fn bank_monitor_snd_tick_callback(c: &mut Cpu) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let monitor = rd32(c, gp.wrapping_add(GP_MONITOR));
    let table = rd32(c, monitor.wrapping_add(MONITOR_VTABLE));
    let slot = table.wrapping_add(SLOT_TICK);
    let this = monitor.wrapping_add(c.lh(slot) as u32);
    let func = rd32(c, slot.wrapping_add(4));
    // The method may leave v0 alone.
    c.g[V0][0] = sx(table);
    call_words(c, func, &[sx(this), sx(monitor)])
}

/// `int BankMonitor_AddTimer(BankMonitor* self, int period, TimerCallback callback, int arg0, int
/// arg1, int arg2, int arg3, int arg4)` (0x2adca0): start a timer and return its slot, or a
/// negative value if none is free. The monitor counts the timers being added, and the search
/// takes the free slot of that number, so an add that interrupts another gets a different slot.
///
/// All eight arguments are whole registers; `callback` is the 8-byte pointer to member. The slot
/// is tested and returned as a whole register too.
#[allow(clippy::too_many_arguments)]
pub fn bank_monitor_add_timer(
    c: &mut Cpu,
    this: u64,
    period: u64,
    callback: u64,
    arg0: u64,
    arg1: u64,
    arg2: u64,
    arg3: u64,
    arg4: u64,
) -> R<u64> {
    let monitor = this as u32;
    let adding = read_audio_base(c, monitor, BANK_MONITOR, |a| a.monitor_re_entry_check);
    let count = sx((adding as u32).wrapping_add(1));
    with_audio_base(c, monitor, BANK_MONITOR, |a| {
        a.monitor_re_entry_check = count as i32
    });
    let slot = call_words(c, FIND_FREE_TIMER, &[this, count])?;
    if slot as i64 >= 0 {
        let timer = (this as u32)
            .wrapping_add(MONITOR_TIMERS)
            .wrapping_add((slot as u32).wrapping_mul(TIMER_SIZE));
        let args = [sx(timer), period, callback, arg0, arg1, arg2, arg3, arg4];
        call_words(c, TIMER_SET, &args)?;
    }
    let adding = read_audio_base(c, monitor, BANK_MONITOR, |a| a.monitor_re_entry_check);
    let count = (adding as u32).wrapping_sub(1);
    with_audio_base(c, monitor, BANK_MONITOR, |a| {
        a.monitor_re_entry_check = count as i32
    });
    Ok(slot)
}

// --- Register adapters. ------------------------------------------------------------------------

fn a_update_bank_monitor_instance(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (inst, sys, dt) = (arg64(c, 0), arg64(c, 1), FpuF32(c.f[12]));
    let r = ssx_audio_system_update_bank_monitor_instance(c, inst, sys, dt);
    finish(c, ra, r);
}

fn a_update_bank_monitor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (sys, dt) = (arg64(c, 0), FpuF32(c.f[12]));
    let r = ssx_audio_system_update_bank_monitor(c, sys, dt);
    finish(c, ra, r);
}

fn a_timer_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (timer, sys) = (arg64(c, 0), arg(c, 1));
    let r = bank_monitor_timer_update(c, timer, sys);
    finish(c, ra, r);
}

fn a_update_timers(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let sys = arg64(c, 0);
    let r = ssx_audio_system_update_timers(c, sys);
    finish(c, ra, r);
}

fn a_snd_tick_callback(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bank_monitor_snd_tick_callback(c);
    finish(c, ra, r);
}

fn a_add_timer(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a: [u64; 8] = std::array::from_fn(|i| arg64(c, i));
    let r = bank_monitor_add_timer(c, a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7]);
    finish(c, ra, r);
}

/// The replacements of this unit: (address, register adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002a_b6b0,
        a_update_bank_monitor_instance,
        "SSXAudioSystem_UpdateBankMonitorInstance",
    ),
    (
        0x002a_b7a0,
        a_update_bank_monitor,
        "SSXAudioSystem_UpdateBankMonitor",
    ),
    (0x002a_b828, a_timer_update, "BankMonitor_TimerUpdate"),
    (0x002a_b8e8, a_update_timers, "SSXAudioSystem_UpdateTimers"),
    (
        0x002a_d998,
        a_snd_tick_callback,
        "BankMonitor_SndTickCallback",
    ),
    (0x002a_dca0, a_add_timer, "BankMonitor_AddTimer"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, elf_image, fill};
    use std::collections::BTreeSet;

    /// This module's fixture range, gate word and magic.
    const BASE: u32 = DATA + 0x63_0000;
    const SPAN: u32 = 0x8000;
    const GATE: u32 = BASE;
    const MAGIC: u32 = 0x5d10_0005;
    /// The fakes' call counter, the call that unwinds, the argument lanes the callback fakes
    /// journal, and whether the monitor tick fake counts its tick.
    const FAKE_N: u32 = BASE + 0x4;
    const UNWIND_AT: u32 = BASE + 0x8;
    const LANES: u32 = BASE + 0xc;
    const TICKS: u32 = BASE + 0x10;
    /// The calls (a bit each) whose fake leaves `v0` as it finds it.
    const KEEP_V0: u32 = BASE + 0x14;
    /// A callback that runs as generated code once its call is journalled (0: none).
    const REAL_BODY: u32 = BASE + 0x18;
    /// `v0`, `pc`, `sp` and `ra` after the run.
    const RESULT: u32 = BASE + 0x20;
    /// Four stores `{ call, address, value }` that a callee makes behind the caller's back.
    const STORES: u32 = BASE + 0x40;
    /// The fakes' whole `v0` and their journal (0x60 bytes each: target, entry address,
    /// `a0`..`t3`, `f12`..`f15`, a free word) by call index.
    const ANSWERS: u32 = BASE + 0x100;
    const JOURNAL: u32 = BASE + 0x400;
    const MAX_CALLS: u32 = 80;

    /// Fixture objects.
    const INST: u32 = BASE + 0x2400;
    const TIMER: u32 = BASE + 0x2600;
    const OTHER_GP: u32 = BASE + 0x2800;
    const SYS: u32 = BASE + 0x3000;
    const HOLDER_A: u32 = BASE + 0x3800;
    const HOLDER_B: u32 = BASE + 0x3810;
    const SOUND_A: u32 = BASE + 0x4000;
    const SOUND_B: u32 = BASE + 0x5000;
    const MONITOR: u32 = BASE + 0x6000;
    const TABLE: u32 = BASE + 0x7000;
    const MONITOR_B: u32 = BASE + 0x7400;

    /// The game's callback constants (plain functions; deltas 0, 21856 and 280).
    const CALLBACKS: [u32; 25] = [
        0x004a_3600,
        0x004a_3648,
        0x004a_3650,
        0x004a_3658,
        0x004a_3678,
        0x004a_3680,
        0x004a_3688,
        0x004a_3690,
        0x004a_3698,
        0x004a_36a0,
        0x004a_36a8,
        0x004a_36b0,
        0x004a_36b8,
        0x004a_36c0,
        0x004a_36d0,
        0x004a_36e8,
        0x004a_36f0,
        0x004a_3700,
        0x004a_3748,
        0x004a_37d8,
        0x004a_37e0,
        0x004a_3838,
        0x004a_3840,
        0x004a_3848,
        0x004a_3850,
    ];
    /// The two of them whose functions store: `SSXAudioSystem_SectionSpeechTimerCallback`
    /// (0x2a4a68) clears a word and answers 1; 0x2b3e20 moves a song's control value on and
    /// answers 1 once it has arrived, else 0.
    const SPEECH_TIMER_CALLBACK: u32 = 0x004a_36f0;
    const SPEECH_TIMER: u32 = 0x002a_4a68;
    const CONTROL_RAMP_CALLBACK: u32 = 0x004a_3850;
    const CONTROL_RAMP: u32 = 0x002b_3e20;
    /// The bank monitor vtables: the audio system's two (deltas -28272 and -22792) and the
    /// monitor's own.
    const VT_SYSTEM: u32 = 0x0048_3648;
    const VT_SYSTEM_BASE: u32 = 0x0048_3760;
    const VT_MONITOR: u32 = 0x0048_3b48;
    /// An address outside the function table with the sign bit set: the call lands in the `miss`
    /// hook, and the function lane shows its sign extension.
    const NO_FUNCTION: u32 = 0x8000_4000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn pick<T: Copy>(r: &mut Rng, of: &[T]) -> T {
        of[r.next_u32() as usize % of.len()]
    }

    /// The mixed-radix digits of a seed: each branch-steering value takes its own.
    struct Digits(u32);

    impl Digits {
        fn of<T: Copy>(&mut self, of: &[T]) -> T {
            let n = of.len() as u32;
            let d = self.0 % n;
            self.0 /= n;
            of[d as usize]
        }
    }

    /// `v` as a whole register: sign-extended, or under a negative or a positive upper word.
    fn wide(r: &mut Rng, v: u32) -> u64 {
        let upper = r.next_u32();
        match r.next_u32() % 3 {
            0 => sx(v),
            1 => ((upper | 0x8000_0000) as u64) << 32 | v as u64,
            _ => ((upper >> 1 | 1) as u64) << 32 | v as u64,
        }
    }

    fn wide_any(r: &mut Rng) -> u64 {
        (r.next_u32() as u64) << 32 | r.next_u32() as u64
    }

    // --- Fake callees. ------------------------------------------------------------------------

    thread_local! {
        /// The fixture range as the unwinding fake left it.
        static AT_UNWIND: std::cell::RefCell<Vec<u32>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }

    fn snapshot(c: &mut Cpu) -> Vec<u32> {
        (0..SPAN / 4).map(|i| c.bus.read32(BASE + 4 * i)).collect()
    }

    /// Count and journal a call: the lanes in `lanes` (bit 0 `a0` .. bit 7 `t3`, whole registers;
    /// 0: the fixture's `LANES`) and `f12`..`f15`; not `sp`, the old bodies had frames and the
    /// typed ones have none. Returns its number.
    fn journal(c: &mut Cpu, target: u32, lanes: u32) -> u32 {
        let n = c.bus.read32(FAKE_N);
        c.bus.write32(FAKE_N, n + 1);
        let row = n.min(MAX_CALLS - 1);
        let at = JOURNAL + 0x60 * row;
        let lanes = if lanes == 0 {
            c.bus.read32(LANES)
        } else {
            lanes
        };
        c.bus.write32(at, target);
        c.bus.write32(at + 4, c.pc);
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            if lanes >> i & 1 != 0 {
                let v = c.g[reg][0];
                c.bus.write64(at + 8 + 8 * i as u32, v);
            }
        }
        for i in 0..4 {
            let v = c.f[12 + i as usize];
            c.bus.write32(at + 0x48 + 4 * i, v);
        }
        n
    }

    /// One fake call: journal it; make the callee's own stores (`effect`) and the fixture's;
    /// clobber the caller-saved registers; answer `ANSWERS[n]`; return, or unwind at the chosen
    /// call.
    fn fake_call(c: &mut Cpu, target: u32, lanes: u32, effect: fn(&mut Cpu)) {
        let n = journal(c, target, lanes);
        let row = n.min(MAX_CALLS - 1);
        effect(c);
        for i in 0..4 {
            let s = STORES + 0x10 * i;
            if c.bus.read32(s) == n {
                let (a, v) = (c.bus.read32(s + 4), c.bus.read32(s + 8));
                c.bus.write32(a, v);
            }
        }
        for (i, reg) in [AT, A0, A1, A2, A3, T0, T1, T2, T3, V1]
            .into_iter()
            .enumerate()
        {
            c.g[reg][0] = (0x1111 + i as u64) << 32 | (0x1000 + 0x10 * n as u64 + i as u64);
        }
        for (i, f) in [0, 12, 13, 14, 15].into_iter().enumerate() {
            c.f[f] = 0x4000_0001 + 0x100 * i as u32 + n;
        }
        if c.bus.read32(KEEP_V0) >> n.min(31) & 1 == 0 {
            c.g[V0][0] = c.bus.read64(ANSWERS + 8 * row);
        }
        c.pc = if n == c.bus.read32(UNWIND_AT) {
            let s = snapshot(c);
            AT_UNWIND.with(|a| *a.borrow_mut() = s);
            0xdead_0000 | n << 4
        } else {
            c.g[RA][0] as u32
        };
    }

    fn no_effect(_: &mut Cpu) {}

    /// A call to an address outside the function table.
    fn fake_miss(c: &mut Cpu, target: u32) {
        fake_call(c, target, 0, no_effect);
    }

    /// `BankMonitor_Tick` counts a tick unless the monitor is stopped.
    fn tick_effect(c: &mut Cpu) {
        let monitor = c.g[A0][0] as u32;
        if c.bus.read32(TICKS) != 0 && c.bus.read32(monitor + 0x94) == 0 {
            let n = c.bus.read32(monitor + 0x88);
            c.bus.write32(monitor + 0x88, n.wrapping_add(1));
        }
    }

    /// `BankMonitor_TimerKill` clears the active flag and sets both times to -1.
    fn kill_effect(c: &mut Cpu) {
        let t = c.g[A0][0] as u32;
        c.bus.write32(t, 0);
        c.bus.write32(t + TIMER_LEFT, u32::MAX);
        c.bus.write32(t + TIMER_PERIOD, u32::MAX);
    }

    /// `BankMonitor_TimerSet` fills the whole timer.
    fn set_effect(c: &mut Cpu) {
        let t = c.g[A0][0] as u32;
        let callback = c.g[A2][0];
        let words = [
            1,
            c.g[A1][0] as u32,
            c.g[A1][0] as u32,
            callback as u32,
            (callback >> 32) as u32,
        ];
        for (i, v) in words.into_iter().enumerate() {
            c.bus.write32(t + 4 * i as u32, v);
        }
        for (i, reg) in [A3, T0, T1, T2, T3].into_iter().enumerate() {
            let v = c.g[reg][0] as u32;
            c.bus.write32(t + 0x18 + 4 * i as u32, v);
        }
    }

    macro_rules! gated_fakes {
        ($(($fake:ident, $target:expr, $shard:ident, $generated:ident, $slot:ident, $lanes:expr, $effect:expr)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($fake), ssx3_ee::$shard::$generated);
                    }
                    if c.bus.read32(REAL_BODY) == $target {
                        journal(c, $target, $lanes);
                        // Without the oracle (replay, record) the port stands in for it.
                        if crate::difftest::vectors::replay() {
                            return fall_back(c, prev_cell($fake), ssx3_ee::$shard::$generated);
                        }
                        return ssx3_ee::$shard::$generated(c);
                    }
                    fake_call(c, $target, $lanes, $effect);
                }
            )*
            fn arm(c: &mut Cpu) {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    use std::ptr::addr_of_mut;
                    $(hook(addr_of_mut!(ssx3_ee::$shard::$slot), $fake, prev_cell($fake));)*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    // Every callee, at its override slot: the direct callees with the lanes they read, then the
    // callbacks and vtable methods, whose lanes the fixture chooses (`LANES`).
    #[rustfmt::skip]
    gated_fakes!(
        (fake_poll_free, INSTANCE_POLL_FREE, s08, f_002abb80__generated, OVERRIDE_002ABB80, 0b1, no_effect),
        (fake_update_3d, INSTANCE_UPDATE_3D, s08, f_002ac868__generated, OVERRIDE_002AC868, 0b11, no_effect),
        (fake_update_instance, UPDATE_BANK_MONITOR_INSTANCE, s08, f_002ab6b0__generated, OVERRIDE_002AB6B0, 0b11, no_effect),
        (fake_timer_update, TIMER_UPDATE, s08, f_002ab828__generated, OVERRIDE_002AB828, 0b11, no_effect),
        (fake_timer_kill, TIMER_KILL, s08, f_002ad940__generated, OVERRIDE_002AD940, 0b1, kill_effect),
        (fake_timer_set, TIMER_SET, s08, f_002ad888__generated, OVERRIDE_002AD888, 0xff, set_effect),
        (fake_find_free, FIND_FREE_TIMER, s08, f_002adc30__generated, OVERRIDE_002ADC30, 0b11, no_effect),
        (fake_tick, BANK_MONITOR_TICK, s08, f_002adc10__generated, OVERRIDE_002ADC10, 0, tick_effect),
        (fake_update_timers, 0x002a_b8e8, s08, f_002ab8e8__generated, OVERRIDE_002AB8E8, 0, no_effect),
        (fake_update_monitor, 0x002a_b7a0, s08, f_002ab7a0__generated, OVERRIDE_002AB7A0, 0, no_effect),
        (fake_stop_by_owner, 0x002a_d4d8, s08, f_002ad4d8__generated, OVERRIDE_002AD4D8, 0, no_effect),
        (fake_stop_all, 0x0028_5f48, s07, f_00285f48__generated, OVERRIDE_00285F48, 0, no_effect),
        (fake_stop_by_callback, 0x0028_5f80, s07, f_00285f80__generated, OVERRIDE_00285F80, 0, no_effect),
        (fake_trigger_timer, 0x0028_9448, s07, f_00289448__generated, OVERRIDE_00289448, 0, no_effect),
        (fake_song_end, 0x0028_e088, s07, f_0028e088__generated, OVERRIDE_0028E088, 0, no_effect),
        (fake_music_cue, 0x0028_e548, s07, f_0028e548__generated, OVERRIDE_0028E548, 0, no_effect),
        (fake_next_song, 0x0028_e068, s07, f_0028e068__generated, OVERRIDE_0028E068, 0, no_effect),
        (fake_delayed, 0x0029_0018, s07, f_00290018__generated, OVERRIDE_00290018, 0, no_effect),
        (fake_base_loop, 0x0029_2cb8, s07, f_00292cb8__generated, OVERRIDE_00292CB8, 0, no_effect),
        (fake_surface_loop, 0x0029_2da0, s07, f_00292da0__generated, OVERRIDE_00292DA0, 0, no_effect),
        (fake_surface_remote, 0x0029_2ef8, s07, f_00292ef8__generated, OVERRIDE_00292EF8, 0, no_effect),
        (fake_edge_loop, 0x0029_3018, s07, f_00293018__generated, OVERRIDE_00293018, 0, no_effect),
        (fake_delayed_pitched, 0x0029_0358, s07, f_00290358__generated, OVERRIDE_00290358, 0, no_effect),
        (fake_avalanche, 0x0029_e4a0, s08, f_0029e4a0__generated, OVERRIDE_0029E4A0, 0, no_effect),
        (fake_rider_say, 0x002a_1388, s08, f_002a1388__generated, OVERRIDE_002A1388, 0, no_effect),
        (fake_crowd_pitch, 0x002a_77a8, s08, f_002a77a8__generated, OVERRIDE_002A77A8, 0, no_effect),
        (fake_midi_play, 0x002a_8b28, s08, f_002a8b28__generated, OVERRIDE_002A8B28, 0, no_effect),
        (fake_stream_start, 0x002b_1268, s08, f_002b1268__generated, OVERRIDE_002B1268, 0, no_effect),
        (fake_stream_wait, 0x002b_1348, s08, f_002b1348__generated, OVERRIDE_002B1348, 0, no_effect),
        (fake_loop_timer, 0x002b_4740, s08, f_002b4740__generated, OVERRIDE_002B4740, 0, no_effect),
        (fake_forward_slot1, 0x002b_4540, s08, f_002b4540__generated, OVERRIDE_002B4540, 0, no_effect),
        (fake_bank_idle, 0x002b_47c0, s08, f_002b47c0__generated, OVERRIDE_002B47C0, 0, no_effect),
        (fake_ambience_loop, 0x0029_1430, s07, f_00291430__generated, OVERRIDE_00291430, 0, no_effect),
        (fake_wipeout_loop, 0x0029_6e18, s08, f_00296e18__generated, OVERRIDE_00296E18, 0, no_effect),
        (fake_wipeout_loop2, 0x0029_7430, s08, f_00297430__generated, OVERRIDE_00297430, 0, no_effect),
        (fake_boost_loop, 0x0029_8d88, s08, f_00298d88__generated, OVERRIDE_00298D88, 0, no_effect),
        (fake_speech_timer, SPEECH_TIMER, s08, f_002a4a68__generated, OVERRIDE_002A4A68, 0, no_effect),
        (fake_control_ramp, CONTROL_RAMP, s08, f_002b3e20__generated, OVERRIDE_002B3E20, 0, no_effect),
    );

    // --- Harness. -----------------------------------------------------------------------------

    type Fix = dyn Fn(&mut Cpu, &mut Rng, u32);

    /// A machine with the game's image, the fixture range full of random words, whole random
    /// answers, no unwind and no stores; then the test's own fixture.
    fn setup(c: &mut Cpu, seed: u32, entry: u32, fix: &Fix) {
        let mut r = fakes::machine(c, seed, 0x5d10_0000 ^ entry as u64, 0);
        elf_image(c);
        fill(c, &mut r, BASE, SPAN / 4);
        arm(c);
        c.hooks.miss = fake_miss;
        c.pc = entry;
        put32(c, FAKE_N, 0);
        put32(c, UNWIND_AT, u32::MAX);
        put32(c, LANES, 0);
        put32(c, TICKS, 0);
        put32(c, KEEP_V0, 0);
        put32(c, REAL_BODY, 0);
        for i in 0..4 {
            put32(c, STORES + 0x10 * i, u32::MAX);
        }
        fix(c, &mut r, seed);
    }

    /// Callee store number `i`: at call `call`, `value` goes to `at`.
    fn callee_stores(c: &mut Cpu, i: u32, call: u32, at: u32, value: u32) {
        let s = STORES + 0x10 * i;
        put32(c, s, call);
        put32(c, s + 4, at);
        put32(c, s + 8, value);
    }

    fn answer(c: &mut Cpu, call: u32, v0: u64) {
        c.bus.write64(ANSWERS + 8 * call, v0);
    }

    fn calls(c: &mut Cpu) -> u32 {
        c.bus.read32(FAKE_N)
    }

    /// Journalled argument lane `i` of call `call`.
    fn lane(c: &mut Cpu, call: u32, i: u32) -> u64 {
        c.bus.read64(JOURNAL + 0x60 * call + 8 + 8 * i)
    }

    fn run(seeds: u32, entry: u32, old: fn(&mut Cpu), typed: fn(&mut Cpu), fix: &Fix) {
        fakes::boundary_mapped(
            old,
            typed,
            seeds,
            &|c, seed| {
                setup(c, seed, entry, fix);
                maybe_adopt_vbases(c, seed, entry);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// The three functions that find the sound object through the two virtual-base words.
    const READS_SOUND_OBJECT: [u32; 3] = [0x002a_b6b0, 0x002a_b7a0, 0x002a_b8e8];

    /// About half of the boundary runs of [`READS_SOUND_OBJECT`] (a hash of the seed): the
    /// virtual-base words ([`SYS_SOUND`] and both holders) are live typed words with wrong bytes
    /// behind them, after every raw write of the fixture. Not when a callee replaces one of them:
    /// the fakes store raw, and the game never changes them after its constructors.
    fn maybe_adopt_vbases(c: &mut Cpu, seed: u32, entry: u32) {
        let words = [SYS + SYS_SOUND, HOLDER_A, HOLDER_B];
        let changed = (0..4).any(|i| {
            let s = STORES + 0x10 * i;
            c.bus.read32(s) != u32::MAX && words.contains(&c.bus.read32(s + 4))
        });
        if READS_SOUND_OBJECT.contains(&entry)
            && !changed
            && seed.wrapping_mul(0x9e37_79b9) >> 31 == 1
        {
            for at in words {
                crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, at);
            }
        }
    }

    /// The branches the old body takes over the seeds, as `labels` reads them off the machine
    /// after each run, are exactly `want`.
    fn reaches(
        seeds: u32,
        entry: u32,
        old: fn(&mut Cpu),
        fix: &Fix,
        labels: &dyn Fn(&mut Cpu, u32) -> Vec<&'static str>,
        want: &[&'static str],
    ) {
        // It runs the old body outside the harness: live only (a replay has none).
        if crate::difftest::vectors::replay() {
            return;
        }
        let mut seen = BTreeSet::new();
        for seed in 0..seeds {
            let mut c = crate::difftest::fresh();
            setup(&mut c, seed, entry, fix);
            old(&mut c);
            seen.extend(labels(&mut c, seed));
        }
        let want: BTreeSet<&str> = want.iter().copied().collect();
        assert_eq!(seen, want);
    }

    /// Unwinds at each call index in `at`, on every seventh seed. Both bodies must stop at that
    /// call: no later call, nothing stored after it, `pc` the unwind address, and the same `v0`
    /// and fixture range (not `sp`: the old body left its frame open there). Every index must be
    /// reached.
    fn unwinds(
        seeds: u32,
        entry: u32,
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        fix: &Fix,
        at: &[u32],
    ) {
        // It compares with the old body outside the harness and keeps no outcomes: live only.
        if crate::difftest::vectors::replay() {
            return;
        }
        for &n in at {
            let mut reached = 0;
            for seed in (0..seeds).step_by(7) {
                let mut ends = Vec::new();
                for f in [old, typed] {
                    let mut c = crate::difftest::fresh();
                    setup(&mut c, seed, entry, fix);
                    put32(&mut c, UNWIND_AT, n);
                    AT_UNWIND.with(|a| a.borrow_mut().clear());
                    f(&mut c);
                    if calls(&mut c) <= n {
                        ends.push(None);
                        continue;
                    }
                    let what = format!("seed {seed} unwind at call {n}");
                    assert_eq!(calls(&mut c), n + 1, "{what}: calls after the unwind");
                    assert_eq!(c.pc, 0xdead_0000 | n << 4, "{what}: pc");
                    let now = snapshot(&mut c);
                    let then = AT_UNWIND.with(|a| a.take());
                    assert!(now == then, "{what}: stored after the unwind");
                    ends.push(Some((c.g[V0][0], now)));
                }
                assert!(
                    ends[0] == ends[1],
                    "seed {seed} unwind at call {n}: old and typed differ"
                );
                reached += ends[0].is_some() as u32;
            }
            assert!(reached > 0, "no seed unwinds at call {n}");
        }
    }

    /// The comparison and the unwinds again with callees that leave `v0` alone at each of the
    /// calls `at`: the caller, or whoever sees the unwind, then finds what the function put there.
    fn keeps_v0(
        seeds: u32,
        entry: u32,
        [old, typed]: [fn(&mut Cpu); 2],
        [old_kept, typed_kept]: [fn(&mut Cpu); 2],
        fix: &'static Fix,
        at: &[u32],
    ) {
        for &n in at {
            let keep = move |c: &mut Cpu, r: &mut Rng, seed: u32| {
                fix(c, r, seed);
                put32(c, KEEP_V0, 1 << n);
            };
            run(seeds, entry, old_kept, typed_kept, &keep);
            unwinds(seeds, entry, old, typed, &keep, &[n]);
        }
    }

    /// Runs `$f` and leaves whole `v0`, `pc`, `sp` and `ra` in `RESULT`.
    macro_rules! with_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                let f: fn(&mut Cpu) = $f;
                f(c);
                let (v0, pc, sp, ra) = (c.g[V0][0], c.pc, c.g[SP][0], c.g[RA][0]);
                c.bus.write64(RESULT, v0);
                c.bus.write32(RESULT + 8, pc);
                c.bus.write64(RESULT + 0x10, sp);
                c.bus.write64(RESULT + 0x18, ra);
            }
        };
    }

    // --- Pointers to members. -----------------------------------------------------------------

    #[derive(Clone, Copy, PartialEq)]
    enum Shape {
        /// Index 0: no callback for an instance; the slot before the table for a timer.
        IndexZero,
        /// One of the game's constants.
        Constant,
        /// A plain function with another negative index and a delta of either sign.
        Plain,
        /// A slot of one of the game's vtables.
        GameTable,
        /// A slot of a made-up vtable: deltas of either sign, junk in the unused half.
        MadeTable,
    }

    /// Two pointer-to-member words of `shape` for an owner at `owner`, with the vtable pointer
    /// (if any) stored at one of `vptr_offsets`.
    fn member(
        c: &mut Cpu,
        r: &mut Rng,
        shape: Shape,
        owner: u32,
        vptr_offsets: &[i32],
    ) -> [u32; 2] {
        let functions = [0x0029_0018, 0x002a_77a8, 0x002b_1348, NO_FUNCTION];
        let func = pick(r, &functions);
        let delta = pick(r, &[0, 0x140, -0x140, 0x5560, -4]) as u32 & 0xffff;
        let vptr_offset = pick(r, vptr_offsets) as u32;
        let vptr = owner.wrapping_add(vptr_offset);
        let virtual_word = r.next_u32() << 16 | vptr_offset & 0xffff;
        match shape {
            Shape::IndexZero => {
                put32(c, vptr, VT_SYSTEM + 0x10);
                [delta, virtual_word]
            }
            Shape::Constant => {
                let at = pick(r, &CALLBACKS);
                [c.bus.read32(at), c.bus.read32(at + 4)]
            }
            Shape::Plain => {
                let index = pick(r, &[0xffff, 0xfffe, 0x8000]);
                [index << 16 | delta, func]
            }
            Shape::GameTable => {
                let (table, index) = pick(
                    r,
                    &[
                        (VT_SYSTEM, 2),
                        (VT_SYSTEM, 3),
                        (VT_SYSTEM, 4),
                        (VT_SYSTEM, 5),
                        (VT_SYSTEM, 6),
                        (VT_SYSTEM_BASE, 2),
                        (VT_SYSTEM_BASE, 6),
                        (VT_MONITOR, 2),
                    ],
                );
                put32(c, vptr, table);
                [index << 16 | delta, virtual_word]
            }
            Shape::MadeTable => {
                let index = pick(r, &[1u32, 2, 7]);
                let slot = TABLE + 8 * (index - 1);
                let slot_delta = pick(r, &[0x24, -0x24, 0x7ffc, -0x8000]) as u32 & 0xffff;
                let junk = r.next_u32() << 16;
                put32(c, slot, junk | slot_delta);
                put32(c, slot + 4, func);
                put32(c, vptr, TABLE);
                [index << 16 | delta, virtual_word]
            }
        }
    }

    /// `sys` at `owner` with the sound object `sound` behind its first holder and [`SOUND_B`]
    /// behind the second.
    fn system(c: &mut Cpu, owner: u32, sound: u32) {
        put32(c, owner + SYS_SOUND, HOLDER_A);
        put32(c, HOLDER_A, sound);
        put32(c, HOLDER_B, SOUND_B);
    }

    // --- SSXAudioSystem_UpdateBankMonitorInstance. --------------------------------------------

    const INSTANCE_SEEDS: u32 = 4 * 6 * 5 * 5;

    /// Digits: the poll's answer (zero twice, 1, only the upper word), `dt` (positive, the
    /// smallest normal, a denormal, both zeros, negative), the callback's shape, and `sys` (canonical,
    /// under a sign-bit upper word, without a sound object, null, null in the low word only).
    /// Behind the caller's back: the poll installs the callback on one seed in two; the poll or
    /// the callback replaces the holder or the sound object.
    fn instance_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let mut d = Digits(seed);
        let free = d.of(&[0, 0, 1, 0x1_0000_0000]);
        let dt = d.of(&[
            0x3c88_8889,
            0x0080_0000,
            0x0000_0001,
            0,
            0x8000_0000,
            0xbc88_8889,
        ]);
        let shape = d.of(&[
            Shape::IndexZero,
            Shape::Constant,
            Shape::Plain,
            Shape::GameTable,
            Shape::MadeTable,
        ]);
        let (sys, has_sound) = d.of(&[
            (SYS as u64, true),
            (0x8000_0001_0000_0000 | SYS as u64, true),
            (SYS as u64, false),
            (0, true),
            (0x0000_0001_0000_0000, true),
        ]);
        answer(c, 0, free);
        c.f[12] = dt;
        put32(c, LANES, 0b111);

        let owner = sys as u32;
        system(c, owner, SOUND_A);
        let offsets: &[i32] = if owner == 0 {
            &[0, 0x40]
        } else {
            &[0, 0x40, -0x40]
        };
        let words = member(c, r, shape, owner, offsets);
        let at = INST + INSTANCE_CALLBACK;
        if r.next_u32() % 2 == 0 {
            // The callback found before the poll is another one.
            let before = pick(r, &CALLBACKS);
            for i in 0..2 {
                let old = if shape == Shape::IndexZero {
                    c.bus.read32(before + 4 * i)
                } else {
                    0
                };
                put32(c, at + 4 * i, old);
                callee_stores(c, i, 0, at + 4 * i, words[i as usize]);
            }
        } else {
            put32(c, at, words[0]);
            put32(c, at + 4, words[1]);
        }

        let call = r.next_u32() % 2;
        if !has_sound {
            if r.next_u32() % 2 == 0 {
                put32(c, HOLDER_A, 0);
            } else {
                callee_stores(c, 2, 0, HOLDER_A, 0);
            }
        } else {
            match r.next_u32() % 3 {
                0 => {}
                1 => callee_stores(c, 2, call, owner + SYS_SOUND, HOLDER_B),
                _ => callee_stores(c, 2, call, HOLDER_A, SOUND_B),
            }
        }
        c.g[A0][0] = wide(r, INST);
        c.g[A1][0] = sys;
    }

    fn instance_labels(c: &mut Cpu, seed: u32) -> Vec<&'static str> {
        let made = calls(c);
        if made == 1 {
            let free = c.bus.read64(ANSWERS);
            return vec![match free {
                0 => "dt not positive",
                1 => "free",
                _ => "free in the upper word",
            }];
        }
        let index = c.bus.read16(INST + INSTANCE_CALLBACK + MEMBER_INDEX) as i16;
        let callback = match (made, index) {
            (2, 0) => "no callback",
            (3, i) if i < 0 => "plain callback",
            (3, i) if i > 0 => "virtual callback",
            _ => "unexpected",
        };
        let sys = seed / (4 * 6 * 5) % 5;
        let monitor = match (sys, lane(c, made - 1, 1)) {
            (0 | 1, 1..) => "monitor",
            (2, 0) => "no sound object",
            (3, 0) => "no system",
            (4, 1..) => "system null in the low word only",
            _ => "unexpected",
        };
        vec![callback, monitor]
    }

    with_v0!(old_instance, ssx3_ee::s08::f_002ab6b0__generated);
    with_v0!(typed_instance, a_update_bank_monitor_instance);

    /// Reaches: free (low word, upper word only), `dt` not above zero, no callback, the plain and
    /// the virtual callback, and all four ways to the monitor pointer.
    #[test]
    fn ssx_audio_system_update_bank_monitor_instance_boundary() {
        let entry = 0x002a_b6b0;
        let old = ssx3_ee::s08::f_002ab6b0__generated;
        run(
            INSTANCE_SEEDS,
            entry,
            old_instance,
            typed_instance,
            &instance_fix,
        );
        reaches(
            INSTANCE_SEEDS,
            entry,
            old,
            &instance_fix,
            &instance_labels,
            &[
                "dt not positive",
                "free",
                "free in the upper word",
                "no callback",
                "plain callback",
                "virtual callback",
                "monitor",
                "no sound object",
                "no system",
                "system null in the low word only",
            ],
        );
        unwinds(
            INSTANCE_SEEDS,
            entry,
            old,
            a_update_bank_monitor_instance,
            &instance_fix,
            &[0, 1, 2],
        );
        keeps_v0(
            INSTANCE_SEEDS,
            entry,
            [old, a_update_bank_monitor_instance],
            [old_instance, typed_instance],
            &instance_fix,
            &[1, 2],
        );
    }

    // --- SSXAudioSystem_UpdateBankMonitor. ----------------------------------------------------

    const MONITOR_SEEDS: u32 = 2 * 3 * 5 * 5;

    /// Digits: the pause flag (0, 1, only the sign bit), what a callee changes (nothing, the
    /// holder, the sound object, the instance array, the pause flag) and at which call.
    fn monitor_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let mut d = Digits(seed);
        let paused = d.of(&[0, 1, 0x8000_0000]);
        let change = d.of(&[0, 1, 2, 3, 4]);
        let call = d.of(&[0, 1, 31, 62, 63]);
        system(c, SYS, SOUND_A);
        put32(c, SOUND_A + SOUND_PAUSED, paused);
        // The instances are only passed on; one array lies where the sign extension shows.
        put32(c, SOUND_A + SOUND_INSTANCES, 0x8012_3400);
        put32(c, SOUND_B + SOUND_INSTANCES, 0x0098_7600);
        match change {
            0 => {}
            1 => callee_stores(c, 0, call, SYS + SYS_SOUND, HOLDER_B),
            2 => callee_stores(c, 0, call, HOLDER_A, SOUND_B),
            3 => callee_stores(c, 0, call, SOUND_A + SOUND_INSTANCES, 0x00a0_0000),
            _ => callee_stores(c, 0, call, SOUND_A + SOUND_PAUSED, (paused == 0) as u32),
        }
        c.f[12] = pick(r, &[0x3c88_8889, 0xbc88_8889, 0x8000_0000, 0x7fff_ffff]);
        c.g[A0][0] = wide(r, SYS);
    }

    fn monitor_labels(c: &mut Cpu, seed: u32) -> Vec<&'static str> {
        let dt = c.bus.read32(JOURNAL + 0x48);
        vec![match (calls(c), seed % 3, dt) {
            (64, 0, 1..) => "running",
            (64, 1 | 2, 0) => "paused",
            _ => "unexpected",
        }]
    }

    with_v0!(old_monitor, ssx3_ee::s08::f_002ab7a0__generated);
    with_v0!(typed_monitor, a_update_bank_monitor);

    /// Reaches: running and paused, each through all 64 instances.
    #[test]
    fn ssx_audio_system_update_bank_monitor_boundary() {
        let entry = 0x002a_b7a0;
        let old = ssx3_ee::s08::f_002ab7a0__generated;
        run(
            MONITOR_SEEDS,
            entry,
            old_monitor,
            typed_monitor,
            &monitor_fix,
        );
        reaches(
            MONITOR_SEEDS,
            entry,
            old,
            &monitor_fix,
            &monitor_labels,
            &["running", "paused"],
        );
        unwinds(
            MONITOR_SEEDS,
            entry,
            old,
            a_update_bank_monitor,
            &monitor_fix,
            &[0, 1, 31, 63],
        );
    }

    // --- BankMonitor_TimerUpdate. -------------------------------------------------------------

    const TIMER_SEEDS: u32 = 3 * 6 * 5 * 4;

    /// Digits: the active flag, the time left (14 fires, 15 and 16 do not; 0; the two sides of the
    /// subtraction's wrap), the callback's shape and its answer (0, 1, only the upper word, a
    /// negative word). The callback changes the period and the time left on one seed in two each.
    fn timer_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let mut d = Digits(seed);
        let active = d.of(&[1, 0, 0x8000_0000]);
        let left = d.of(&[14, 15, 16, 0, 0x8000_0009, 0x8000_000a]);
        let shape = d.of(&[
            Shape::Constant,
            Shape::Plain,
            Shape::GameTable,
            Shape::MadeTable,
            Shape::IndexZero,
        ]);
        let done = d.of(&[0, 1, 0x1_0000_0000, 0xffff_ffff_8000_0000]);
        let words = member(c, r, shape, SYS, &[0, 0x40, -0x40]);
        // t0 is the vtable slot, or for a plain callback what the timer's caller had there.
        put32(c, LANES, 0b1_1111);
        c.g[T0][0] = wide_any(r) | 1 << 63;
        let any = r.next_u32();
        let period = pick(r, &[0, 50, 0x7fff_fff0, any]);
        for (at, v) in [
            (TIMER_ACTIVE, active),
            (TIMER_PERIOD, period),
            (TIMER_LEFT, left),
            (TIMER_CALLBACK, words[0]),
            (TIMER_CALLBACK + MEMBER_FUNC, words[1]),
        ] {
            put32(c, TIMER + at, v);
        }
        for (i, at) in [(0, TIMER_PERIOD), (1, TIMER_LEFT)] {
            if r.next_u32() % 2 == 0 {
                let v = r.next_u32();
                callee_stores(c, i, 0, TIMER + at, v);
            }
        }
        answer(c, 0, done);
        c.g[A0][0] = wide(r, TIMER);
        c.g[A1][0] = wide(r, SYS);
    }

    fn timer_labels(c: &mut Cpu, seed: u32) -> Vec<&'static str> {
        let made = calls(c);
        if made == 0 {
            let active = c.bus.read32(TIMER + TIMER_ACTIVE) != 0;
            return vec![if active { "not due" } else { "inactive" }];
        }
        let index = c.bus.read16(TIMER + TIMER_CALLBACK + MEMBER_INDEX) as i16;
        let answer = seed / (3 * 6 * 5) % 4;
        vec![
            match index {
                ..0 => "plain callback",
                0 => "index zero",
                _ => "virtual callback",
            },
            match (made, answer) {
                (1, 0) => "re-armed",
                (2, 2) => "killed by the upper word",
                (2, 1 | 3) => "killed",
                _ => "unexpected",
            },
        ]
    }

    with_v0!(old_timer, ssx3_ee::s08::f_002ab828__generated);
    with_v0!(typed_timer, a_timer_update);

    /// Reaches: inactive, not due, and due with every callback shape, re-armed and killed.
    #[test]
    fn bank_monitor_timer_update_boundary() {
        let entry = 0x002a_b828;
        let old = ssx3_ee::s08::f_002ab828__generated;
        run(TIMER_SEEDS, entry, old_timer, typed_timer, &timer_fix);
        reaches(
            TIMER_SEEDS,
            entry,
            old,
            &timer_fix,
            &timer_labels,
            &[
                "inactive",
                "not due",
                "plain callback",
                "index zero",
                "virtual callback",
                "re-armed",
                "killed",
                "killed by the upper word",
            ],
        );
        unwinds(TIMER_SEEDS, entry, old, a_timer_update, &timer_fix, &[0, 1]);
        keeps_v0(
            TIMER_SEEDS,
            entry,
            [old, a_timer_update],
            [old_timer, typed_timer],
            &timer_fix,
            &[0, 1],
        );
    }

    /// The two callbacks that store, as their real bodies, behind the timer that calls them. Even
    /// seeds: the speech timer's word is set. Odd seeds: a control value moves up, down or not at
    /// all, from below, at or past the end (as a signed byte's word), in the player at `a0`.
    fn storing_callback_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let (at, real) = if seed % 2 == 0 {
            (SPEECH_TIMER_CALLBACK, SPEECH_TIMER)
        } else {
            (CONTROL_RAMP_CALLBACK, CONTROL_RAMP)
        };
        put32(c, REAL_BODY, real);
        put32(c, LANES, 0b1_1111);
        // The callback constant itself (the synthetic image has hash words there): a plain
        // function (index -1) with one of the game's deltas.
        let delta: u16 = if real == SPEECH_TIMER { 0 } else { 280 };
        put32(c, at, 0xffff_0000 | delta as u32);
        put32(c, at + 4, real);
        let words = [c.bus.read32(at), c.bus.read32(at + 4)];
        assert_eq!(words[1], real);
        for (at, v) in [
            (TIMER_ACTIVE, 1),
            (TIMER_PERIOD, 40),
            (TIMER_LEFT, 10),
            (TIMER_CALLBACK, words[0]),
            (TIMER_CALLBACK + MEMBER_FUNC, words[1]),
        ] {
            put32(c, TIMER + at, v);
        }
        let this = SYS.wrapping_add(words[0] as i16 as u32);
        if real == SPEECH_TIMER {
            put32(c, this + SPEECH_WORD, 0x1234_5678);
        } else {
            let step = pick(r, &[1f32, -1.0, 0.0, 200.0]);
            let now = pick(r, &[0f32, 62.5, 63.0, 64.0, 65.0, 127.0]);
            put32(c, this + 0x408, SONG);
            put32(c, this + 0x40c, step.to_bits());
            put32(c, this + 0x410, now.to_bits());
            put32(c, this + 0x414, pick(r, &[0, 64, 127]));
        }
        c.g[A0][0] = wide(r, TIMER);
        c.g[A1][0] = wide(r, SYS);
    }

    const SPEECH_WORD: u32 = 0x5818;
    const SONG: u32 = BASE + 0x2700;

    fn storing_callback_labels(c: &mut Cpu, seed: u32) -> Vec<&'static str> {
        let killed = match calls(c) {
            1 => false,
            2 => c.bus.read32(TIMER + TIMER_ACTIVE) == 0,
            _ => return vec!["unexpected"],
        };
        let delta = c.bus.read16(SPEECH_TIMER_CALLBACK) as i16 as u32;
        let word = c.bus.read32(SYS.wrapping_add(delta) + SPEECH_WORD);
        vec![match (seed % 2, killed) {
            (0, true) if word == 0 => "speech timer killed",
            (1, false) => "ramp goes on",
            (1, true) => "ramp killed",
            _ => "unexpected",
        }]
    }

    /// Reaches: the speech timer's callback, which clears its word and ends the timer, and the
    /// control ramp both on its way and at its end. The songs' bytes are in the compared memory.
    #[test]
    fn bank_monitor_timer_update_runs_the_storing_callbacks() {
        let entry = 0x002a_b828;
        let old = ssx3_ee::s08::f_002ab828__generated;
        run(120, entry, old_timer, typed_timer, &storing_callback_fix);
        reaches(
            120,
            entry,
            old,
            &storing_callback_fix,
            &storing_callback_labels,
            &["speech timer killed", "ramp goes on", "ramp killed"],
        );
    }

    // --- SSXAudioSystem_UpdateTimers. ---------------------------------------------------------

    const TIMERS_SEEDS: u32 = 2 * 4 * 4 * 5;

    /// Digits: the stop flag (0 twice, 1, only the sign bit), what a callee changes (nothing, the
    /// holder, the sound object, the stop flag) and at which call (0 is the monitor's tick).
    fn timers_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let mut d = Digits(seed);
        let stopped = d.of(&[0, 0, 1, 0x8000_0000]);
        let change = d.of(&[0, 1, 2, 3]);
        let call = d.of(&[0, 1, 24, 47, 48]);
        system(c, SYS, SOUND_A);
        put32(c, SOUND_A + SOUND_TIMERS_STOPPED, stopped);
        put32(c, LANES, 0b1);
        put32(c, TICKS, 1);
        match change {
            0 => {}
            1 => callee_stores(c, 0, call, SYS + SYS_SOUND, HOLDER_B),
            2 => callee_stores(c, 0, call, HOLDER_A, SOUND_B),
            _ => callee_stores(c, 0, call, SOUND_A + SOUND_TIMERS_STOPPED, 1),
        }
        c.g[A0][0] = wide(r, SYS);
    }

    fn timers_labels(c: &mut Cpu, seed: u32) -> Vec<&'static str> {
        vec![match (calls(c), seed % 4) {
            (49, 0 | 1) => "running",
            (0, 2 | 3) => "stopped",
            _ => "unexpected",
        }]
    }

    with_v0!(old_timers, ssx3_ee::s08::f_002ab8e8__generated);
    with_v0!(typed_timers, a_update_timers);

    /// Reaches: stopped (`v0` is the flag), and running through the tick and all 48 timers.
    #[test]
    fn ssx_audio_system_update_timers_boundary() {
        let entry = 0x002a_b8e8;
        let old = ssx3_ee::s08::f_002ab8e8__generated;
        run(TIMERS_SEEDS, entry, old_timers, typed_timers, &timers_fix);
        reaches(
            TIMERS_SEEDS,
            entry,
            old,
            &timers_fix,
            &timers_labels,
            &["running", "stopped"],
        );
        unwinds(
            TIMERS_SEEDS,
            entry,
            old,
            a_update_timers,
            &timers_fix,
            &[0, 1, 2, 24, 48],
        );
    }

    // --- BankMonitor_SndTickCallback. ---------------------------------------------------------

    const SND_TICK_SEEDS: u32 = 12 * 2 * 4;

    /// Digits: the running job's `gp` (the game's or another, each with its own monitor) and the
    /// monitor's vtable (the game's three, or a made-up one).
    fn snd_tick_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let mut d = Digits(seed);
        let gp = d.of(&[GAME_GP, OTHER_GP]);
        let table = d.of(&[VT_SYSTEM, VT_SYSTEM_BASE, VT_MONITOR, TABLE]);
        put32(c, GAME_GP + GP_MONITOR, MONITOR);
        put32(c, OTHER_GP + GP_MONITOR, MONITOR_B);
        // The game's three tick slots (the synthetic image has hash words there): the audio
        // system's `SSXAudioSystem_UpdateTimers` through its two bases, the monitor's own
        // `BankMonitor_Tick`.
        for (vtable, delta, func) in [
            (VT_SYSTEM, -28272i16, 0x002a_b8e8),
            (VT_SYSTEM_BASE, -22792, 0x002a_b8e8),
            (VT_MONITOR, 0, BANK_MONITOR_TICK),
        ] {
            put32(c, vtable + SLOT_TICK, delta as u16 as u32);
            put32(c, vtable + SLOT_TICK + 4, func);
        }
        for monitor in [MONITOR, MONITOR_B] {
            put32(c, monitor + MONITOR_VTABLE, table);
        }
        let junk = r.next_u32() << 16;
        let delta = pick(r, &[0x24, -0x24, 0x7ffc, -0x8000]) as u32 & 0xffff;
        put32(c, TABLE + SLOT_TICK, junk | delta);
        let func = pick(r, &[0x002a_b8e8, 0x002a_dc10, NO_FUNCTION]);
        put32(c, TABLE + SLOT_TICK + 4, func);
        put32(c, LANES, 0b11);
        c.g[GP][0] = sx(gp);
    }

    fn snd_tick_labels(c: &mut Cpu, _seed: u32) -> Vec<&'static str> {
        let target = c.bus.read32(JOURNAL);
        vec![
            match lane(c, 0, 1) as u32 {
                MONITOR => "the game's gp",
                MONITOR_B => "another gp",
                _ => "unexpected",
            },
            match (calls(c), target) {
                (1, 0x002a_b8e8) => "audio system tick",
                (1, 0x002a_dc10) => "monitor tick",
                (1, NO_FUNCTION) => "other function",
                _ => "unexpected",
            },
        ]
    }

    with_v0!(old_snd_tick, ssx3_ee::s08::f_002ad998__generated);
    with_v0!(typed_snd_tick, a_snd_tick_callback);

    /// Reaches: the one path, with every tick method the game's tables hold and both `gp` values.
    #[test]
    fn bank_monitor_snd_tick_callback_boundary() {
        let entry = 0x002a_d998;
        let old = ssx3_ee::s08::f_002ad998__generated;
        run(
            SND_TICK_SEEDS,
            entry,
            old_snd_tick,
            typed_snd_tick,
            &snd_tick_fix,
        );
        reaches(
            SND_TICK_SEEDS,
            entry,
            old,
            &snd_tick_fix,
            &snd_tick_labels,
            &[
                "the game's gp",
                "another gp",
                "audio system tick",
                "monitor tick",
                "other function",
            ],
        );
        unwinds(
            SND_TICK_SEEDS,
            entry,
            old,
            a_snd_tick_callback,
            &snd_tick_fix,
            &[0],
        );
        keeps_v0(
            SND_TICK_SEEDS,
            entry,
            [old, a_snd_tick_callback],
            [old_snd_tick, typed_snd_tick],
            &snd_tick_fix,
            &[0],
        );
    }

    // --- BankMonitor_AddTimer. ----------------------------------------------------------------

    const ADD_SEEDS: u32 = 8 * 4 * 3 * 2;

    /// Digits: the slot found (the first, second and last, one past the last, -1, a positive
    /// register whose low word is -1, a negative one whose low word is 3, a positive one with an
    /// upper word), the count of timers being added, and which callee changes that count (none,
    /// the search, the timer setup). For the low word -1 the timer lies over the count, and the
    /// setup itself stores there.
    fn add_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let mut d = Digits(seed);
        let slot = d.of(&[
            0,
            1,
            47,
            48,
            u64::MAX,
            0x0000_0001_ffff_ffff,
            0xffff_ffff_0000_0003,
            0x0000_0001_0000_0002,
        ]);
        let count = d.of(&[0, 5, 0x7fff_ffff, 0xffff_ffff]);
        let change = d.of(&[None, Some(0), Some(1)]);
        answer(c, 0, slot);
        put32(c, MONITOR + MONITOR_ADDING, count);
        if let Some(call) = change {
            let v = r.next_u32();
            callee_stores(c, 0, call, MONITOR + MONITOR_ADDING, v);
        }
        for reg in [A1, A2, A3, T0, T1, T2, T3] {
            c.g[reg][0] = wide_any(r);
        }
        if r.next_u32() % 2 == 0 {
            let at = pick(r, &CALLBACKS);
            c.g[A2][0] = c.bus.read64(at);
        }
        c.g[A0][0] = wide(r, MONITOR);
    }

    fn add_labels(c: &mut Cpu, _seed: u32) -> Vec<&'static str> {
        let slot = c.bus.read64(ANSWERS);
        vec![match (calls(c), slot as i64, slot as i32) {
            (1, -1, _) => "no free timer",
            (1, ..0, 0..) => "negative in the upper word only",
            (2, 0.., ..0) => "negative in the low word only",
            (2, 0.., 0..) => "started",
            _ => "unexpected",
        }]
    }

    with_v0!(old_add, ssx3_ee::s08::f_002adca0__generated);
    with_v0!(typed_add, a_add_timer);

    /// Reaches: no free timer and started, each also with disagreeing upper and low words.
    #[test]
    fn bank_monitor_add_timer_boundary() {
        let entry = 0x002a_dca0;
        let old = ssx3_ee::s08::f_002adca0__generated;
        run(ADD_SEEDS, entry, old_add, typed_add, &add_fix);
        reaches(
            ADD_SEEDS,
            entry,
            old,
            &add_fix,
            &add_labels,
            &[
                "no free timer",
                "negative in the upper word only",
                "negative in the low word only",
                "started",
            ],
        );
        unwinds(ADD_SEEDS, entry, old, a_add_timer, &add_fix, &[0, 1]);
    }
}
