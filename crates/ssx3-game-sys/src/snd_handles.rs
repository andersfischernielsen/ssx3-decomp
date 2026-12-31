//! Sound handles and voice channels of the EA sound driver: looking a handle up, walking the
//! channels it owns, setting their pitch and pan, stopping and releasing them, the volume and
//! pitch each channel ends up with, and the driver's service call and default lock hooks.
//!
//! A handle names the first channel of a sound in its low byte. A sound with several voices
//! gives all its channels the same group byte; one of them is the group's master.
//!
//! The driver state block ([`STATE`]) and the channel table stay in guest memory, reached
//! through the named offsets below: the mixer, the voice allocator and the driver tick share
//! them. Other guest functions are called by address. The walk over a handle's channels keeps
//! its position either in a guest word (the installed entry) or in a Rust value (the callers in
//! this file).
//!
//! Left out on purpose: cycle charges, event delivery inside the loops, saved registers and the
//! scratch the old code left in registers that are not results.

use crate::abi::{arg64, ret, set_ret};
use crate::call::Unwound;
use crate::guest_call::call_words;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
// The functions over the channel table moved to `snd::channels`; their old paths stay.
pub use crate::snd::channels::*;

type R<T> = Result<T, Unwound>;

// --- Guest functions called by address. ---------------------------------------------------------

const HANDLE_TO_CHANNEL: u32 = 0x003b_a6e8;
const MUTEX_LOCK: u32 = 0x003c_3380;
const MUTEX_UNLOCK: u32 = 0x003c_33e0;

// --- Guest data. --------------------------------------------------------------------------------

// Channel fields (`CHANPUB`).

// Play option fields (`SNDPLAYOPTS`).
const OPT_VOLUME: u32 = 0x00;
const OPT_BEND: u32 = 0x01;
const OPT_KEY: u32 = 0x02;
const OPT_VELOCITY: u32 = 0x03;
const OPT_DRY: u32 = 0x04;
const OPT_FX: u32 = 0x05;
const OPT_AZIMUTH: u32 = 0x08;
const OPT_ELEVATION: u32 = 0x0a;
const OPT_PITCH_MULT: u32 = 0x0c;
const OPT_TIME_MULT: u32 = 0x0e;
/// `u16`: another 4.12 factor.
const OPT_MULT_10: u32 = 0x10;
const OPT_FILTER: u32 = 0x12;
const OPT_LOWPASS: u32 = 0x14;
const OPT_HIGHPASS: u32 = 0x16;

/// The middle of a pitch bend or oscillator byte.
const BEND_CENTRE: u32 = 0x40;
const LEVEL_MAX: u64 = 0x7f;
const MIDDLE_C: u64 = 0x3c;
/// 1.0 as a 4.12 factor.
const FACTOR_ONE: u64 = 0x1000;

// --- Helpers. -----------------------------------------------------------------------------------

// --- Driver state. ------------------------------------------------------------------------------

/// `void SND_DefaultLock(void)` (0x3b5860): the driver's default lock hook, which takes its
/// recursive mutex. Returns the whole register `SND_MutexLock` leaves in `v0`.
pub fn default_lock(c: &mut Cpu) -> R<u64> {
    call_words(c, MUTEX_LOCK, &[])
}

/// `void SND_DefaultUnlock(void)` (0x3b5880): the driver's default unlock hook, which gives its
/// recursive mutex back. Returns the whole register `SND_MutexUnlock` leaves in `v0`.
pub fn default_unlock(c: &mut Cpu) -> R<u64> {
    call_words(c, MUTEX_UNLOCK, &[])
}

// --- Handles. -----------------------------------------------------------------------------------

/// `int SND_IsHandleDone(int handle)` (0x3b8ab8): 1 when the handle no longer names a playing
/// sound (`SND_HandleToChannel` answers a negative word), else 0. The handle is passed on as the
/// whole register.
pub fn is_handle_done(c: &mut Cpu, handle: u64) -> R<u32> {
    let channel = call_words(c, HANDLE_TO_CHANNEL, &[handle])?;
    Ok(channel as u32 >> 31)
}

/// `int SND_InitPlayParams(SNDPLAYOPTS* opts)` (0x3ba020): fill a block of play options with the
/// defaults: full volume, velocity, dry and effect levels, the bend centred, middle C, straight
/// ahead, all factors 1.0, no filter and the lowpass wide open. Bytes 6 and 7 are left alone.
/// Always 0.
pub fn init_play_params(c: &mut Cpu, opts: u32) -> u32 {
    let at = |offset: u32| opts.wrapping_add(offset);
    c.sb(at(OPT_KEY), MIDDLE_C);
    c.sh(at(OPT_MULT_10), FACTOR_ONE);
    c.sh(at(OPT_LOWPASS), 0xffff);
    c.sb(at(OPT_BEND), BEND_CENTRE as u64);
    c.sb(at(OPT_FX), LEVEL_MAX);
    c.sh(at(OPT_ELEVATION), 0);
    c.sh(at(OPT_PITCH_MULT), FACTOR_ONE);
    c.sh(at(OPT_TIME_MULT), FACTOR_ONE);
    c.sh(at(OPT_FILTER), 0);
    c.sh(at(OPT_HIGHPASS), 0);
    c.sb(at(OPT_VELOCITY), LEVEL_MAX);
    c.sb(at(OPT_VOLUME), LEVEL_MAX);
    c.sb(at(OPT_DRY), LEVEL_MAX);
    c.sh(at(OPT_AZIMUTH), 0);
    0
}

// --- Channels. ----------------------------------------------------------------------------------

// --- Adapters. ----------------------------------------------------------------------------------

/// Return to the caller with a whole `v0`; an unwind leaves the machine as the callee left it.
fn done(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_default_lock(c: &mut Cpu) {
    adapt(c, e_default_lock)
}

fn e_default_lock(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(default_lock(c)?))
}

fn a_default_unlock(c: &mut Cpu) {
    adapt(c, e_default_unlock)
}

fn e_default_unlock(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(default_unlock(c)?))
}

fn a_is_handle_done(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = is_handle_done(c, arg64(c, 0)).map(sx);
    done(c, ra, r);
}

fn a_init_play_params(c: &mut Cpu) {
    adapt(c, e_init_play_params)
}

fn e_init_play_params(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(init_play_params(c, a.w(0))))
}

/// SND_IsHandleDone called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_is_handle_done(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b8ab8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_is_handle_done)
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
        let ra = c.g[RA][0];
        let r = is_handle_done(c, ssx3_ee_rt::cpu::sx(x0)).map(sx);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_InitPlayParams called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_init_play_params(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ba020;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_init_play_params)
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
        let v = init_play_params(c, x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003b_5860, a_default_lock, "SND_DefaultLock"),
    (0x003b_5880, a_default_unlock, "SND_DefaultUnlock"),
    (0x003b_8ab8, a_is_handle_done, "SND_IsHandleDone"),
    (0x003b_a020, a_init_play_params, "SND_InitPlayParams"),
];
