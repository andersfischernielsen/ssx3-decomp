//! The sound driver's critical-section depth and its zero-input callbacks.
//!
//! `seg_2B4578.c:1927/1947` declares `SNDSYS_entercritical(void)` and
//! `SNDSYS_leavecritical(void)`, with `void (*gMutexLockFn[])(void)` and
//! `void (*gMutexUnlockFn_58D8[])(void)`. The original ELF initializes those
//! slots to DefaultMutexLockFn (0x3b5860) and DefaultMutexUnlockFn (0x3b5880).
//! Their declared SNDI_mutexlock/unlock targets are the native, zero-input
//! owners in `ssx3-game/src/game/lib/mutex.rs:67/78`.
//!
//! All fourteen instructions of each wrapper were checked. Neither reads
//! incoming a2/a3, t0-t3 or floating-point lanes. They physically survive to
//! the indirect call, but the callback interface consumes none of them.
//! Lock replaces a0 with the hook at 0x3b58a8; unlock replaces a0 with 0x450000
//! and a1 with the hook at 0x3b58e8/0x3b58f0. After the call, lock only reloads
//! and increments the live depth; unlock only restores ra/sp. Thus there is
//! no continuation consumer of any incoming argument lane or callback result.

use crate::abi;
use crate::call::{Flow, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::RA;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_sys::snd::driver;

pub fn snd_lock(c: &mut Cpu) -> Flow {
    let (hook, _) = driver::lock_hooks(c);
    gcall(c, hook, [])?;
    // The callback can change the depth, including wrapping it.
    let depth = driver::lock_depth(c);
    driver::set_lock_depth(c, depth.wrapping_add(1));
    Ok(())
}

pub fn snd_unlock(c: &mut Cpu) -> Flow {
    let depth = driver::lock_depth(c);
    let (_, hook) = driver::lock_hooks(c);
    driver::set_lock_depth(c, depth.wrapping_sub(1));
    gcall(c, hook, [])?;
    Ok(())
}

fn lock_adapter(c: &mut Cpu) {
    adapt(c, lock_adapter_entry)
}

fn lock_adapter_entry(c: &mut Cpu, _: &Args) -> Done {
    snd_lock(c)?;
    Ok(Out::VOID)
}

fn unlock_adapter(c: &mut Cpu) {
    adapt(c, unlock_adapter_entry)
}

fn unlock_adapter_entry(c: &mut Cpu, _: &Args) -> Done {
    snd_unlock(c)?;
    Ok(Out::VOID)
}

/// SND_Lock called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_lock_adapter(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b58a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(lock_adapter)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let return_address = c.g[RA][0];
        if snd_lock(c).is_ok() {
            c.g[RA][0] = return_address;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_Unlock called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_unlock_adapter(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b58d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(unlock_adapter)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let return_address = c.g[RA][0];
        if snd_unlock(c).is_ok() {
            c.g[RA][0] = return_address;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003b_58a0, lock_adapter, "SND_Lock"),
    (0x003b_58d8, unlock_adapter, "SND_Unlock"),
];
