//! The EA library's stream files, timer callbacks, BIG archive lookup and string search as typed
//! Rust (`target/gate/native/n3/list-n3-w1-ealib.txt`), without registers, guest frames for
//! locals or cycle charges:
//!
//! - a stream file is the block `StreamFile_Create` lays out (its fields keep their addresses and
//!   layout, the register-level readers still use them); the field names below are descriptive,
//!   the C++ source has none;
//! - the timer callback table (`0x51ed98`, sixteen records of 0x10 bytes) and its counters keep
//!   their addresses;
//! - callees that are still register-level (`StreamFile_Validate`, the request queue, the EA
//!   mutex, `EA_Mem*`, the file layer) are called by address with `gcall`, also those of this
//!   unit, so the override table (and the tests' fakes) see every call;
//! - buffers a register-level callee fills or reads (`StreamFile_Validate`'s two results, the
//!   debug text, the `va_list` spills, the play options) are lent with `scratch::lend`, the only
//!   guest stack use;
//! - event delivery inside the loops is not reproduced (native code charges no cycles).
//!
//! Not reproduced on purpose: `v0` of the functions the C++ declares `void` (the old bodies left
//! whatever the last call returned there): `StreamFile_OnClose`, `IssueRead`, `CancelRequest`,
//! `CancelAll`, `EATimer_AddCallback`, `EAFile_FreeRequest`.

#[cfg(test)]
const EA_THREAD_DESTROY: u32 = 0x003e_51a0;
/// Register-level callees of the timer, thread and debug functions.
#[cfg(test)]
const EA_TIMER_GET_TICKS: u32 = 0x003e_4e98;
#[cfg(test)]
const EA_TIMER_DEADLINE_PASSED: u32 = 0x003e_4f80;
use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{Unwound, gcall};
use crate::waits::{At, pass_scanline};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::scratch::lend;

/// The replacements of this unit: (address, register adapter, name).
/// SNDMIDI_Stop called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_midi_stop(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b9920;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_midi_stop)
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
        let handle = x0;
        guest_ret(c, |c| midi_stop(c, handle).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDMIDI_GetStatus called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_midi_get_status(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b9fc8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_midi_get_status)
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
        let handle = x0;
        guest_ret(c, |c| midi_get_status(c, handle).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_FreeRequest called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_file_free_request(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003de7b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_file_free_request)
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
        let a = x0;
        guest_ret(c, |c| file_free_request(c, a).map(|_| None));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// StreamFile_LookupRequest called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_lookup_request(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003dfdd0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_lookup_request)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (stream, handle) = (x0, x1);
        let v = lookup_request(c, stream, handle);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// StreamFile_IssueRead called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_issue_read(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e03d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_issue_read)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (sf, priority) = (x0, x1);
        guest_ret(c, |c| issue_read(c, sf, priority).map(|_| None));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// StreamFile_CalcMemSize called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_calc_mem_size(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e06b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_calc_mem_size)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = calc_mem_size(x0, x1, x2);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// StreamFile_SetStarved called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_set_starved(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e0b98;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_set_starved)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (handle, starved) = (x0, x1);
        guest_ret(c, |c| set_starved(c, handle, starved).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// StreamFile_CancelRequest called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_cancel_request(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e0e90;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_cancel_request)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (handle, request) = (x0, x1);
        guest_ret(c, |c| cancel_request(c, handle, request).map(|_| None));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// StreamFile_CancelAll called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_cancel_all(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e1110;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_cancel_all)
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
        let handle = x0;
        guest_ret(c, |c| cancel_all(c, handle).map(|_| None));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EATimer_DeadlinePassed called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_timer_deadline_passed(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e4f80;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_timer_deadline_passed)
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
        guest_ret(c, |c| timer_deadline_passed(c).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EATimer_GetTickRate called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_timer_get_tick_rate(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e5008;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_timer_get_tick_rate)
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
        let v = timer_get_tick_rate(c);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EATimer_AddCallback called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_timer_add_callback(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e57f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_timer_add_callback)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (function, mode, delay) = (x0, x1, x2);
        timer_add_callback(c, function, mode, delay);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EATimer_RemoveCallback called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_timer_remove_callback(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e58c8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_timer_remove_callback)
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
        let function = x0;
        timer_remove_callback(c, function);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EATimer_ServiceCallbacks called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_timer_service_callbacks(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e5928;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_timer_service_callbacks)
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
        let a = x0;
        guest_ret(c, |c| timer_service_callbacks(c, a).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Debug_SetChannelFlag called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_debug_set_channel_flag(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e5a78;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_debug_set_channel_flag)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (device, enable) = (x0, x1);
        debug_set_channel_flag(c, device, enable);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Debug_SetChannelState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_debug_set_channel_state(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e5aa8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_debug_set_channel_state)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (channel, enable) = (x0, x1);
        debug_set_channel_state(c, channel, enable);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Debug_InitChannels called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_debug_init_channels(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e5b60;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_debug_init_channels)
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
        guest_ret(c, |c| debug_init_channels(c).map(|_| None));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Debug_VPrintf called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_debug_v_printf(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e5c78;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_debug_v_printf)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (channel, fmt, ap) = (x0, x1, x2);
        guest_ret(c, |c| debug_v_printf(c, channel, fmt, ap).map(|_| None));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Debug_EnableOutput called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_debug_enable_output(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e5dc8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_debug_enable_output)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (device, enable) = (x0, x1);
        guest_ret(c, |c| debug_enable_output(c, device, enable).map(|_| None));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Debug_EnableChannel called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_debug_enable_channel(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e5ef8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_debug_enable_channel)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (channel, enable) = (x0, x1);
        guest_ret(c, |c| {
            debug_enable_channel(c, channel, enable).map(|_| None)
        });
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EATimer_SetVideoMode called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_timer_set_video_mode(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e6690;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_timer_set_video_mode)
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
        let mode = x0 as i32;
        timer_set_video_mode(c, mode);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// strchr called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_strchr(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00416404;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_strchr)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (s, ch) = (x0, x1);
        let v = strchr(c, s, ch);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDMIDI_NotesFinished called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_midi_notes_finished(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b8ee8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_midi_notes_finished)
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
        let slot = x0;
        guest_ret(c, |c| midi_notes_finished(c, slot).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDMIDI_NoteOn called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_midi_note_on(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b8f78;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_midi_note_on)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (slot, state, ch, key) = (x0, x1, x2, x3);
        guest_ret(c, |c| midi_note_on(c, slot, state, ch, key).map(|_| None));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDMIDI_ControlChange called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_midi_control_change(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b91e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_midi_control_change)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (slot, state, channel, controller) = (x0, x1, x2, x3);
        guest_ret(c, |c| {
            midi_control_change(c, slot, state, channel, controller).map(|_| None)
        });
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDMIDI_PitchBend called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_midi_pitch_bend(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b93c8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_midi_pitch_bend)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (slot, state, channel, data) = (x0, x1, x2, x3);
        guest_ret(c, |c| {
            midi_pitch_bend(c, slot, state, channel, data).map(|_| None)
        });
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDMIDI_FadeVolume called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_midi_fade_volume(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b9f38;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_midi_fade_volume)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (handle, frames, volume) = (x0, x1, x2);
        guest_ret(c, |c| midi_fade_volume(c, handle, frames, volume).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// StreamFile_Destroy called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_destroy(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e0a28;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_destroy)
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
        let handle = x0;
        guest_ret(c, |c| destroy(c, handle).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// StreamFile_SetLowWater called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_set_low_water(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e0b28;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_set_low_water)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (handle, level) = (x0, x1);
        guest_ret(c, |c| set_low_water(c, handle, level).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// StreamFile_QueueFile called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_queue_file(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e0d80;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_queue_file)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (handle, data, len, terminator) = (x0, x1, x2, x3);
        guest_ret(c, |c| {
            queue_file(c, handle, data, len, terminator).map(Some)
        });
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// StreamFile_GetReadState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_get_read_state(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e14f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_get_read_state)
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
        let handle = x0;
        guest_ret(c, |c| get_read_state(c, handle).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// StreamFile_GetBufferSize called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_get_buffer_size(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e1580;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_get_buffer_size)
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
        let handle = x0;
        guest_ret(c, |c| get_buffer_size(c, handle).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EATimer_Delay called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_timer_delay(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e4fb0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_timer_delay)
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
        let dt = x0;
        guest_ret(c, |c| timer_delay(c, dt).map(|_| None));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDMIDI_NoteOff called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_midi_note_off(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b9140;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_midi_note_off)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (slot, channel, key) = (x0, x1, x2);
        guest_ret(c, |c| midi_note_off(c, slot, channel, key).map(|_| None));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_BigFindEntry called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_big_find_entry(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e2768;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_big_find_entry)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64, x1 as u64, x2 as u64, x3 as u64, x4 as u64, 0, 0, 0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (big, name, index, out_offset, out_size) = (x0, x1, x2, x3, x4);
        guest_ret(c, |c| {
            big_find_entry(c, big, name, index, out_offset, out_size).map(Some)
        });
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAC_Unpack called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_eac_unpack(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b47f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_eac_unpack)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (dst, src, a2, a3) = (x0, x1, x2, x3);
        guest_ret(c, |c| eac_unpack(c, dst, src, a2, a3).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x003e_5928,
        adapt_timer_service_callbacks,
        "EATimer_ServiceCallbacks",
    ),
    (0x003d_e7b0, adapt_file_free_request, "EAFile_FreeRequest"),
    (0x003e_2768, adapt_big_find_entry, "EAFile_BigFindEntry"),
    (0x0041_6404, adapt_strchr, "strchr"),
    (0x003e_0118, adapt_on_close, "StreamFile_OnClose"),
    (0x003e_03d0, adapt_issue_read, "StreamFile_IssueRead"),
    (0x003e_57f8, adapt_timer_add_callback, "EATimer_AddCallback"),
    (
        0x003d_fdd0,
        adapt_lookup_request,
        "StreamFile_LookupRequest",
    ),
    (0x003e_06b0, adapt_calc_mem_size, "StreamFile_CalcMemSize"),
    (0x003e_06d8, adapt_create, "StreamFile_Create"),
    (
        0x003e_0948,
        adapt_set_channel_filter,
        "StreamFile_SetChannelFilter",
    ),
    (0x003e_0a28, adapt_destroy, "StreamFile_Destroy"),
    (0x003e_0ad8, adapt_set_priority, "StreamFile_SetPriority"),
    (0x003e_0b28, adapt_set_low_water, "StreamFile_SetLowWater"),
    (0x003e_0b98, adapt_set_starved, "StreamFile_SetStarved"),
    (0x003e_0bf8, adapt_get_channel, "StreamFile_GetChannel"),
    (0x003e_0c58, adapt_get_channel_id, "StreamFile_GetChannelId"),
    (0x003e_0d80, adapt_queue_file, "StreamFile_QueueFile"),
    (
        0x003e_0e90,
        adapt_cancel_request,
        "StreamFile_CancelRequest",
    ),
    (0x003e_1110, adapt_cancel_all, "StreamFile_CancelAll"),
    (0x003e_14f8, adapt_get_read_state, "StreamFile_GetReadState"),
    (
        0x003e_1580,
        adapt_get_buffer_size,
        "StreamFile_GetBufferSize",
    ),
    (
        0x003e_15b8,
        adapt_get_buffered_bytes,
        "StreamFile_GetBufferedBytes",
    ),
    (
        0x003e_15e8,
        adapt_get_chunk_request,
        "StreamFile_GetChunkRequest",
    ),
    (
        0x003e_16b0,
        adapt_get_request_status,
        "StreamFile_GetRequestStatus",
    ),
    (0x003e_4d68, adapt_timer_shutdown, "EATimer_Shutdown"),
    (0x003e_4ea8, adapt_timer_get_delta, "EATimer_GetDelta"),
    (0x003e_4f08, adapt_timer_set_deadline, "EATimer_SetDeadline"),
    (
        0x003e_4f40,
        adapt_timer_wait_deadline,
        "EATimer_WaitDeadline",
    ),
    (
        0x003e_4f80,
        adapt_timer_deadline_passed,
        "EATimer_DeadlinePassed",
    ),
    (0x003e_4fb0, adapt_timer_delay, "EATimer_Delay"),
    (
        0x003e_5008,
        adapt_timer_get_tick_rate,
        "EATimer_GetTickRate",
    ),
    (
        0x003e_5268,
        adapt_thread_destroy_thunk,
        "EAThread_DestroyThunk",
    ),
    (
        0x003e_57d0,
        adapt_timer_clear_callbacks,
        "EATimer_ClearCallbacks",
    ),
    (
        0x003e_58c8,
        adapt_timer_remove_callback,
        "EATimer_RemoveCallback",
    ),
    (0x003e_5a10, adapt_timer_service_for, "EATimer_ServiceFor"),
    (
        0x003e_6690,
        adapt_timer_set_video_mode,
        "EATimer_SetVideoMode",
    ),
    (
        0x003e_5a78,
        adapt_debug_set_channel_flag,
        "Debug_SetChannelFlag",
    ),
    (
        0x003e_5aa8,
        adapt_debug_set_channel_state,
        "Debug_SetChannelState",
    ),
    (0x003e_5b60, adapt_debug_init_channels, "Debug_InitChannels"),
    (0x003e_5c78, adapt_debug_v_printf, "Debug_VPrintf"),
    (0x003e_5d30, adapt_debug_printf, "Debug_Printf"),
    (
        0x003e_5d78,
        adapt_debug_printf_channel2,
        "Debug_PrintfChannel2",
    ),
    (0x003e_5dc8, adapt_debug_enable_output, "Debug_EnableOutput"),
    (
        0x003e_5e38,
        adapt_debug_is_output_enabled,
        "Debug_IsOutputEnabled",
    ),
    (0x003e_5e88, adapt_debug_set_output, "Debug_SetOutput"),
    (
        0x003e_5ef8,
        adapt_debug_enable_channel,
        "Debug_EnableChannel",
    ),
    (
        0x003e_5f48,
        adapt_debug_is_channel_enabled,
        "Debug_IsChannelEnabled",
    ),
    (
        0x003e_5f98,
        adapt_debug_set_channel_name,
        "Debug_SetChannelName",
    ),
    (0x003e_5ff0, adapt_debug_output_direct, "Debug_OutputDirect"),
    (
        0x003e_6428,
        adapt_debug_console_output,
        "Debug_ConsoleOutput",
    ),
    (0x003b_47f8, adapt_eac_unpack, "EAC_Unpack"),
    (0x003b_8de8, adapt_midi_update_fade, "SNDMIDI_UpdateFade"),
    (
        0x003b_8ee8,
        adapt_midi_notes_finished,
        "SNDMIDI_NotesFinished",
    ),
    (0x003b_8f78, adapt_midi_note_on, "SNDMIDI_NoteOn"),
    (0x003b_9140, adapt_midi_note_off, "SNDMIDI_NoteOff"),
    (
        0x003b_91e0,
        adapt_midi_control_change,
        "SNDMIDI_ControlChange",
    ),
    (0x003b_93c8, adapt_midi_pitch_bend, "SNDMIDI_PitchBend"),
    (0x003b_97d8, adapt_midi_init, "SNDMIDI_Init"),
    (0x003b_98c0, adapt_midi_stop_all, "SNDMIDI_StopAll"),
    (0x003b_9920, adapt_midi_stop, "SNDMIDI_Stop"),
    (0x003b_9b68, adapt_midi_set_pitch, "SNDMIDI_SetPitch"),
    (0x003b_9c20, adapt_midi_set_pan, "SNDMIDI_SetPan"),
    (0x003b_9dc8, adapt_midi_resume, "SNDMIDI_Resume"),
    (0x003b_9e48, adapt_midi_set_volume, "SNDMIDI_SetVolume"),
    (0x003b_9f38, adapt_midi_fade_volume, "SNDMIDI_FadeVolume"),
    (0x003b_9fc8, adapt_midi_get_status, "SNDMIDI_GetStatus"),
    (0x003d_2068, adapt_path_copy_event, "PATHI_copyevent"),
    (0x003d_2138, adapt_pending_item_flag, "PendingItem_Bit26"),
];

// ---------------------------------------------------------------------------
// Layout.

/// The stream file block (`StreamFile_Create` lays it out inside the caller's memory).
const SF_MAGIC: u32 = 0x00;
/// The block's mutex (two counter words, `game/lib/mutex.rs`).
const SF_MUTEX: u32 = 0x04;
/// The request records (`SF_NREQ` of 0x124 bytes, a linked list through `RQ_NEXT`).
const SF_REQS: u32 = 0x14;
const SF_NREQ: u32 = 0x18;
/// The channel filter table (`SF_NSUB` of 0xc bytes: filter, parameter, limit).
const SF_SUBS: u32 = 0x1c;
const SF_NSUB: u32 = 0x20;
/// The buffer (channel) table (`SF_NBUF` of 0x10 bytes).
const SF_BUFS: u32 = 0x24;
const SF_NBUF: u32 = 0x28;
/// The ring buffer: start, where the next data goes after a wrap, end.
const SF_RING_START: u32 = 0x2c;
const SF_RING_CUR: u32 = 0x30;
const SF_RING_END: u32 = 0x34;
/// 0 idle, 1 reading, 2 no room.
const SF_STATE: u32 = 0x38;
const SF_PRIORITY: u32 = 0x3c;
const SF_PRIORITY2: u32 = 0x40;
const SF_LOW_WATER: u32 = 0x44;
const SF_STARVED: u32 = 0x48;
const SF_BUFFERED: u32 = 0x4c;
/// The ring cursors: read, start of the pending data, write.
const SF_RD: u32 = 0x50;
const SF_PEND: u32 = 0x54;
const SF_WR: u32 = 0x58;
/// The request list: current, one past the last, the one being cancelled.
const SF_REQ_HEAD: u32 = 0x5c;
const SF_REQ_TAIL: u32 = 0x60;
const SF_REQ_CANCEL: u32 = 0x64;
const SF_REQS_SAVED: u32 = 0x68;
/// The file name buffer (0x100 bytes).
const SF_NAME: u32 = 0x6c;
/// The source an in-memory stream reads (`+0x60` of the block: the request being read).
const SF_SOURCE: u32 = 0x60;
const SF_FILE: u32 = 0x16c;
const SF_OFFSET: u32 = 0x170;
const SF_REQUEST: u32 = 0x174;
const SF_CHUNK: u32 = 0x178;
const SF_MIN_READ: u32 = 0x17c;
/// The size of the block's fixed part.
const SF_FIXED: u32 = 0x180;

/// A request record (0x124 bytes).
const RQ_ID: u32 = 0x00;
const RQ_STATE: u32 = 0x04;
const RQ_NEXT: u32 = 0x0c;
/// 1: the data is in memory.
const RQ_KIND: u32 = 0x10;
const RQ_SRC: u32 = 0x114;
const RQ_LEN: u32 = 0x118;
const RQ_TERM: u32 = 0x11c;
const RQ_END: u32 = 0x120;
const RQ_SIZE: u32 = 0x124;

/// "MRTS": the stream block's signature.
const SF_SIGNATURE: u32 = 0x4d52_5453;

/// The timer: the tick counter, the tick the last service pass saw, the table of sixteen
/// callbacks (function, period, tick due, running) and the adds in progress.
const TIMER_NOW: u32 = 0x0045_0dd0;
const TIMER_SERVICED_AT: u32 = 0x0045_0e04;
const TIMER_ADDING: u32 = 0x0045_0e00;
const TIMER_TABLE: u32 = 0x0051_ed98;
const TIMER_COUNT: u32 = 16;

/// The EAFile request pool's mutex, and the size of the record it clears.
const EAFILE_REQUEST_MUTEX: u32 = 0x0051_9ac4;
const EAFILE_REQUEST_SIZE: u32 = 0x30;

// Register-level callees.
#[cfg(test)]
const STREAM_VALIDATE: u32 = 0x003d_fbd0;
#[cfg(test)]
const STREAM_RING_IN_RANGE: u32 = 0x003d_fc08;
const STREAM_CONSUME_BYTES: u32 = 0x003d_fc48;
const STREAM_ALLOC_REQUEST: u32 = 0x003d_fcd8;
const STREAM_ENQUEUE_REQUEST: u32 = 0x003d_fd58;
#[cfg(test)]
const STREAM_LOOKUP_REQUEST: u32 = 0x003d_fdd0;
const STREAM_FREE_REQUEST: u32 = 0x003d_fe18;
const STREAM_START_NEXT_REQUEST: u32 = 0x003e_0270;
#[cfg(test)]
const STREAM_CALC_MEM_SIZE: u32 = 0x003e_06b0;
#[cfg(test)]
const STREAM_SET_STARVED: u32 = 0x003e_0b98;
#[cfg(test)]
const STREAM_CANCEL_REQUEST: u32 = 0x003e_0e90;
#[cfg(test)]
const STREAM_CANCEL_ALL: u32 = 0x003e_1110;
const STREAM_GET_CHUNK: u32 = 0x003e_12e0;
const STREAM_RELEASE_CHUNK: u32 = 0x003e_13e8;
/// `StreamFile_OnRead` (0x3e0170): the read callback of a stream's requests.
const STREAM_ON_READ: u32 = 0x003e_0170;
/// `func_003E00D8`: the callback an opened stream sets on its request.
const STREAM_ON_OPEN: u32 = 0x003e_00d8;
#[cfg(test)]
const EA_FILE_RELEASE_REQUEST: u32 = 0x003d_d310;
#[cfg(test)]
const EA_FILE_QUEUE_OPEN: u32 = 0x003d_d4e8;
const EA_FILE_QUEUE_READ: u32 = 0x003d_d648;
const EA_FILE_SET_REQUEST_CALLBACK: u32 = 0x003d_cf70;
#[cfg(test)]
const EA_FILE_SET_REQUEST_PRIORITY: u32 = 0x003d_cfc0;
#[cfg(test)]
const EA_FILE_CLOSE: u32 = 0x003d_eca0;
#[cfg(test)]
const EA_MUTEX_INIT: u32 = 0x003e_5698;
#[cfg(test)]
const EA_MUTEX_DESTROY: u32 = 0x003e_56e0;
#[cfg(test)]
const EA_MUTEX_LOCK: u32 = 0x003e_5700;
#[cfg(test)]
const EA_MUTEX_UNLOCK: u32 = 0x003e_5760;
#[cfg(test)]
const EA_MEM_ZERO: u32 = 0x003e_6220;
#[cfg(test)]
const EA_MEM_SET: u32 = 0x003e_6448;
#[cfg(test)]
const EA_MEM_COPY: u32 = 0x003e_6574;
#[cfg(test)]
const EA_THREAD_YIELD: u32 = 0x003e_5398;
#[cfg(test)]
const EA_THREAD_IS_CURRENT: u32 = 0x003e_5440;
#[cfg(test)]
const EA_TIMER_SERVICE_CALLBACKS: u32 = 0x003e_5928;
#[cfg(test)]
const BIG_GET_TYPE: u32 = 0x003e_2500;
const BIG_GET_HEADER_SIZE: u32 = 0x003e_2580;
const BIG_GET_FOOTER: u32 = 0x003e_2610;
#[cfg(test)]
const EA_FILE_STR_ICMP: u32 = 0x003e_2490;
#[cfg(test)]
const STRLEN: u32 = 0x0041_6810;

/// Polls of `StreamFile_Destroy` for the stream to leave the reading state before the machine
/// stops (nothing else can run meanwhile; only a timer callback could change it).
const DESTROY_POLLS: u32 = 0x10_0000;

/// The second half of the EA timer: the tick of the last `EATimer_GetDelta`, the deadline, the
/// hblank count per tick-rate measurement, the cached tick rate and the "tick installed" mark
/// (`hTimerId`, which `EATimer_Init` sets nonzero).
const TIMER_DELTA_AT: u32 = 0x0045_0dec;
const TIMER_DEADLINE: u32 = 0x0045_0de8;
const TIMER_HBLANK_RATE: u32 = 0x0045_0da0;
const TIMER_TICK_RATE: u32 = 0x0045_0dc8;
const TIMER_HANDLER_ID: u32 = 0x0045_0ddc;

#[cfg(test)]
const VSPRINTF: u32 = 0x0041_86c8;
const PRINTF: u32 = 0x0041_75c8;
#[cfg(test)]
const DEBUG_INIT_CHANNELS: u32 = 0x003e_5b60;
#[cfg(test)]
const DEBUG_ENABLE_CHANNEL: u32 = 0x003e_5ef8;
#[cfg(test)]
const DEBUG_ENABLE_OUTPUT: u32 = 0x003e_5dc8;
#[cfg(test)]
const DEBUG_SET_CHANNEL_FLAG: u32 = 0x003e_5a78;
#[cfg(test)]
const DEBUG_SET_CHANNEL_STATE: u32 = 0x003e_5aa8;
#[cfg(test)]
const DEBUG_VPRINTF: u32 = 0x003e_5c78;

// ---------------------------------------------------------------------------
// Helpers.

/// Run a typed body as the register-level function it replaces: `ra` survives the calls the body
/// makes, the result (if any) goes to `v0`, and the function returns. A body that was unwound (a
/// callee that did not come back) leaves the machine as it is.
fn guest_ret(c: &mut Cpu, body: impl FnOnce(&mut Cpu) -> Result<Option<u32>, Unwound>) {
    let ra = c.g[RA][0];
    if let Ok(v) = body(c) {
        if let Some(v) = v {
            set_ret(c, v);
        }
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// Stop the machine with a message.
fn halt(c: &mut Cpu, what: &str) {
    let pc = c.pc;
    (c.hooks.fatal)(c, pc, what);
}

fn rw(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn ww(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// `StreamFile_Validate(handle, &stream, &channel)`: the stream and the channel entry of a
/// handle, or the nonzero code it answered for an invalid one.
fn validate(c: &mut Cpu, handle: u32) -> Result<Result<(u32, u32), u32>, Unwound> {
    lend(
        c,
        0x10,
        |c, sp| -> Result<Result<(u32, u32), u32>, Unwound> {
            let r = crate::ea_stream_file::call_validate(c, handle, sp, sp.wrapping_add(4))?;
            if r != 0 {
                return Ok(Err(r));
            }
            let stream = rw(c, sp);
            let chan = rw(c, sp.wrapping_add(4));
            Ok(Ok((stream, chan)))
        },
    )
}

// ---------------------------------------------------------------------------
// EA timer.

/// `int EATimer_ServiceCallbacks(void* arg)` (0x3e5928): run every timer callback that is due
/// and not already running, as `fn(arg, now - due)`, and schedule it one period after the tick
/// at which it returned. Returns the callbacks' results OR'ed together.
pub fn timer_service_callbacks(c: &mut Cpu, arg: u32) -> Result<u32, Unwound> {
    let now = rw(c, TIMER_NOW);
    ww(c, TIMER_SERVICED_AT, now);
    let mut result = 0;
    for i in 0..TIMER_COUNT {
        let e = TIMER_TABLE + 0x10 * i;
        let function = rw(c, e);
        if function == 0 {
            continue;
        }
        let due = rw(c, e + 8);
        if (rw(c, TIMER_NOW) as i32) < (due as i32) {
            continue;
        }
        if rw(c, e + 0xc) != 0 {
            continue;
        }
        let now = rw(c, TIMER_NOW);
        ww(c, e + 0xc, 1);
        result |= gcall(c, function, [arg, now.wrapping_sub(due)])?;
        let now = rw(c, TIMER_NOW);
        let period = rw(c, e + 4);
        ww(c, e + 0xc, 0);
        ww(c, e + 8, now.wrapping_add(period));
    }
    Ok(result)
}

/// `void EATimer_AddCallback(void (*fn)(), int mode, int delay)` (0x3e57f8, `SYNCTASK_add`): put
/// `fn` into the 16-entry callback table, due `delay` ticks from now. `mode` -1 is stored as 0, 0
/// as 1. An entry already holding `fn` is replaced; otherwise the first free entry, after
/// skipping as many free entries as there are adds in progress (so a nested add from a callback
/// does not take the entry an outer add is about to use). No room: nothing is added.
pub fn timer_add_callback(c: &mut Cpu, function: u32, mode: u32, delay: u32) {
    let mode = if mode != 0xffff_ffff {
        if mode == 0 { 1 } else { mode }
    } else {
        0
    };
    let adding = rw(c, TIMER_ADDING);
    ww(c, TIMER_ADDING, adding.wrapping_add(1));
    let mut skip = adding;
    let mut chosen: Option<u32> = None;
    for i in 0..TIMER_COUNT {
        let held = rw(c, TIMER_TABLE + 0x10 * i);
        if held == function {
            chosen = Some(i);
        } else if held == 0 && chosen.is_none() {
            if skip == 0 {
                chosen = Some(i);
            } else {
                skip -= 1;
            }
        }
    }
    if let Some(i) = chosen {
        let e = TIMER_TABLE + 0x10 * i;
        let now = rw(c, TIMER_NOW);
        ww(c, e, function);
        ww(c, e + 4, mode);
        ww(c, e + 8, now.wrapping_add(delay));
        ww(c, e + 0xc, 0);
    }
    let adding = rw(c, TIMER_ADDING);
    ww(c, TIMER_ADDING, adding.wrapping_sub(1));
}

// ---------------------------------------------------------------------------
// EAFile_FreeRequest, EAFile_BigFindEntry, strchr.

/// `void EAFile_FreeRequest(EAFileRequest* req)` (0x3de7b0): under the request-pool mutex,
/// clears the 0x30-byte request record (a free slot is an all-zero record).
pub fn file_free_request(c: &mut Cpu, req: u32) -> Result<(), Unwound> {
    crate::ea_mutex::call_lock(c, EAFILE_REQUEST_MUTEX)?;
    ssx3_game_libc::mem::call_ea_mem_set(c, req, 0, EAFILE_REQUEST_SIZE)?;
    crate::ea_mutex::call_unlock(c, EAFILE_REQUEST_MUTEX)?;
    Ok(())
}

/// A big-endian field of `width` bytes (1 to 4; any other width reads nothing and gives 0).
fn be_field(c: &mut Cpu, at: u32, width: i32) -> u32 {
    if !(1..=4).contains(&width) {
        return 0;
    }
    let mut v = 0u32;
    for i in 0..width as u32 {
        v = (v << 8) | c.lbu(at.wrapping_add(i)) as u32;
    }
    v
}

/// `char* EAFile_BigFindEntry(const u8* big, const char* name, int index, u32* out_offset,
/// u32* out_size)` (0x3e2768, `BIG_locateentryz`): look an entry up in a BIG archive's directory,
/// by name (case-insensitive) or, when `name` is null, by position. Each directory entry is a
/// big-endian offset field, a big-endian size field and a NUL-terminated name; the field widths
/// depend on the archive type (`C0FB` 3/3, `BIGF` 4/4, `BIG<n>` n/min(n,4), the offset keeping
/// its low 32 bits). The directory runs from the start of entries to the header end minus the
/// optional 8-byte footer. Writes the entry's offset and size through the non-null out pointers
/// (0 when not found) and returns the entry's name pointer, or null.
pub fn big_find_entry(
    c: &mut Cpu,
    big: u32,
    name: u32,
    index: u32,
    out_offset: u32,
    out_size: u32,
) -> Result<u32, Unwound> {
    find_entry(
        c,
        big,
        name,
        index,
        OffsetOutput::Guest(out_offset),
        out_size,
    )
}

/// A BIG archive entry: its name in the directory and where its data starts, both 0 when the
/// archive has no such entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BigEntry {
    pub name: u32,
    pub offset: u32,
}

/// [`big_find_entry`] for typed callers, who want the offset and not the size.
pub fn big_find_entry_value(
    c: &mut Cpu,
    big: u32,
    name: u32,
    index: u32,
) -> Result<BigEntry, Unwound> {
    let mut offset = 0;
    let name = find_entry(c, big, name, index, OffsetOutput::Owned(&mut offset), 0)?;
    Ok(BigEntry { name, offset })
}

/// Where the offset goes: a guest pointer that may be null, or a typed caller's own word.
enum OffsetOutput<'a> {
    Owned(&'a mut u32),
    Guest(u32),
}

impl OffsetOutput<'_> {
    /// Store the offset `read` works out; a null pointer reads and stores nothing.
    fn write(self, c: &mut Cpu, read: impl FnOnce(&mut Cpu) -> u32) {
        match self {
            Self::Owned(offset) => *offset = read(c),
            Self::Guest(0) => {}
            Self::Guest(at) => {
                let value = read(c);
                ww(c, at, value);
            }
        }
    }
}

fn find_entry(
    c: &mut Cpu,
    big: u32,
    name: u32,
    index: u32,
    out_offset: OffsetOutput<'_>,
    out_size: u32,
) -> Result<u32, Unwound> {
    let mut dir = big.wrapping_add(0x10);
    let mut offset_width = 4i32;
    let mut size_width = 4i32;
    let footer = gcall(c, BIG_GET_FOOTER, [big, 0, 0])?;
    let header = gcall(c, BIG_GET_HEADER_SIZE, [big])?;
    let end = big.wrapping_add(header).wrapping_sub(footer);
    let kind = crate::ea_stream_file::call_get_type(c, big)? as i32;
    match kind {
        1 => {
            dir = big.wrapping_add(6);
            offset_width = 3;
            size_width = 3;
        }
        3 => {
            // `BIG<digit>`: offset width = digit, size width = min(digit, 4).
            let digit = (c.lb(big.wrapping_add(3)) as i32).wrapping_sub(0x30);
            offset_width = digit;
            size_width = if digit < 5 { digit } else { 4 };
        }
        _ => {}
    }
    // Walk the entries from `dir`: the entry's offset field is at `entry`, its size field at
    // `entry + offset_width`, its name after both.
    let mut entry = dir;
    let mut found: Option<u32> = None;
    if entry < end {
        let mut position = 0u32;
        loop {
            let size_at = entry.wrapping_add(offset_width as u32);
            let name_at = size_at.wrapping_add(size_width as u32);
            if name != 0 {
                if crate::eafile::call_adapt_str_icmp(c, name_at, name)? == 0 {
                    found = Some(name_at);
                    break;
                }
            } else {
                if position == index {
                    found = Some(name_at);
                    break;
                }
                position = position.wrapping_add(1);
            }
            let len = ssx3_game_lib::memory::call_strlen_a(c, name_at)?;
            entry = name_at.wrapping_add(len).wrapping_add(1);
            if entry >= end {
                break;
            }
        }
    }
    let Some(name_at) = found else {
        out_offset.write(c, |_| 0);
        if out_size != 0 {
            ww(c, out_size, 0);
        }
        return Ok(0);
    };
    out_offset.write(c, |c| {
        if offset_width < 5 {
            be_field(c, entry, offset_width)
        } else {
            // Wider than 4 bytes: the low 32 bits are the last four.
            let low = entry.wrapping_add(offset_width as u32).wrapping_sub(4);
            be_field(c, low, 4)
        }
    });
    if out_size != 0 {
        let size_at = entry.wrapping_add(offset_width as u32);
        let value = be_field(c, size_at, size_width);
        ww(c, out_size, value);
    }
    Ok(name_at)
}

/// `char* strchr(const char* s, int ch)` (0x416404, newlib): the first `(char)ch` in `s` (the
/// terminating NUL counts), or null. (The old body skipped 8 or 16 bytes at a time; the result
/// is the same as a byte walk.)
pub fn strchr(c: &mut Cpu, s: u32, ch: u32) -> u32 {
    let ch = ch & 0xff;
    let mut p = s;
    loop {
        let b = c.lbu(p) as u32 & 0xff;
        if b == ch {
            return p;
        }
        if b == 0 {
            return 0;
        }
        p = p.wrapping_add(1);
    }
}

// ---------------------------------------------------------------------------
// Stream files: simple accessors.

/// `u32 StreamFile_LookupRequest(stream, handle)` (0x3dfdd0): the request record of `handle`
/// (its index in the low byte), or 0 when out of range, mismatched or free.
pub fn lookup_request(c: &mut Cpu, stream: u32, handle: u32) -> u32 {
    let index = handle & 0xff;
    if (index as i32) >= (rw(c, stream + SF_NREQ) as i32) {
        return 0;
    }
    let req = rw(c, stream + SF_REQS).wrapping_add(index.wrapping_mul(RQ_SIZE));
    if rw(c, req + RQ_ID) != handle {
        return 0;
    }
    if rw(c, req + RQ_STATE) == 0 {
        return 0;
    }
    req
}

/// `u32 StreamFile_CalcMemSize(requests, subs, buffers)` (0x3e06b0): the bytes a stream block
/// with that many request records, filter entries and buffer entries takes.
pub fn calc_mem_size(requests: u32, subs: u32, buffers: u32) -> u32 {
    requests
        .wrapping_mul(RQ_SIZE)
        .wrapping_add(subs.wrapping_mul(0xc))
        .wrapping_add(SF_FIXED)
        .wrapping_add(buffers << 4)
        .wrapping_add(0x40)
}

/// `u32 StreamFile_GetReadState(handle)` (0x3e14f8): the stream's state word, or 0 when the
/// handle is invalid.
pub fn get_read_state(c: &mut Cpu, handle: u32) -> Result<u32, Unwound> {
    Ok(match validate(c, handle)? {
        Ok((stream, _)) => rw(c, stream + SF_STATE),
        Err(_) => 0,
    })
}

/// `u32 StreamFile_GetBufferSize(handle)` (0x3e1580): the ring buffer's size in bytes, or 0.
pub fn get_buffer_size(c: &mut Cpu, handle: u32) -> Result<u32, Unwound> {
    Ok(match validate(c, handle)? {
        Ok((stream, _)) => {
            let start = rw(c, stream + SF_RING_START);
            rw(c, stream + SF_RING_END).wrapping_sub(start)
        }
        Err(_) => 0,
    })
}

/// `u32 StreamFile_GetBufferedBytes(handle)` (0x3e15b8): bytes currently buffered, or 0.
pub fn get_buffered_bytes(c: &mut Cpu, handle: u32) -> Result<u32, Unwound> {
    Ok(match validate(c, handle)? {
        Ok((stream, _)) => rw(c, stream + SF_BUFFERED),
        Err(_) => 0,
    })
}

/// `u32 StreamFile_GetChannel(handle, index)` (0x3e0bf8): the buffer entry `index` (1-based), or
/// 0 when out of range.
pub fn get_channel(c: &mut Cpu, handle: u32, index: u32) -> Result<u32, Unwound> {
    let Ok((stream, _)) = validate(c, handle)? else {
        return Ok(0);
    };
    let index = index as i32;
    if index <= 0 || (rw(c, stream + SF_NBUF) as i32) < index {
        return Ok(0);
    }
    let table = rw(c, stream + SF_BUFS);
    Ok(table.wrapping_add((index as u32) << 4).wrapping_sub(0x10))
}

/// `u32 StreamFile_GetChannelId(handle)` (0x3e0c58): the id word of the handle's channel entry
/// (`+4`), or 0 when the handle is invalid.
pub fn get_channel_id(c: &mut Cpu, handle: u32) -> Result<u32, Unwound> {
    Ok(match validate(c, handle)? {
        Ok((_, chan)) => rw(c, chan + 4),
        Err(_) => 0,
    })
}

/// `u32 StreamFile_GetRequestStatus(handle, request)` (0x3e16b0): the state word of a queued
/// request, or 0 when absent or the handle is invalid.
pub fn get_request_status(c: &mut Cpu, handle: u32, request: u32) -> Result<u32, Unwound> {
    let Ok((stream, _)) = validate(c, handle)? else {
        return Ok(0);
    };
    let req = call_adapt_lookup_request(c, stream, request)?;
    Ok(if req == 0 { 0 } else { rw(c, req + RQ_STATE) })
}

/// `u32 StreamFile_SetPriority(handle, priority, sub)` (0x3e0ad8): stores the stream's priority
/// pair. Returns the stream (what the old body left in `v0`), or the validation code.
pub fn set_priority(c: &mut Cpu, handle: u32, priority: u32, sub: u32) -> Result<u32, Unwound> {
    let (stream, _) = match validate(c, handle)? {
        Ok(v) => v,
        Err(code) => return Ok(code),
    };
    ww(c, stream + SF_PRIORITY, priority);
    ww(c, stream + SF_PRIORITY2, sub);
    Ok(stream)
}

/// `u32 StreamFile_SetLowWater(handle, level)` (0x3e0b28): stores the starvation threshold and
/// re-arms starvation (`StreamFile_SetStarved`) when the buffered bytes fall on the other side
/// of the new threshold than of the old one. The result is what the old body left in `v0`.
pub fn set_low_water(c: &mut Cpu, handle: u32, level: u32) -> Result<u32, Unwound> {
    let (stream, _) = match validate(c, handle)? {
        Ok(v) => v,
        Err(code) => return Ok(code),
    };
    let old = rw(c, stream + SF_LOW_WATER);
    ww(c, stream + SF_LOW_WATER, level);
    let buffered = rw(c, stream + SF_BUFFERED) as i32;
    let below_new = buffered < level as i32;
    let below_old = buffered < old as i32;
    if below_new != below_old {
        return call_adapt_set_starved(c, handle, below_new as u32);
    }
    Ok(below_old as u32)
}

/// `u32 StreamFile_SetStarved(handle, starved)` (0x3e0b98): latches the starved flag and, while
/// the stream is reading, re-arms its file request's priority. The result is what the old body
/// left in `v0`.
pub fn set_starved(c: &mut Cpu, handle: u32, starved: u32) -> Result<u32, Unwound> {
    let (stream, _) = match validate(c, handle)? {
        Ok(v) => v,
        Err(code) => return Ok(code),
    };
    ww(c, stream + SF_STARVED, starved);
    if starved == 0 {
        return Ok(stream);
    }
    let state = rw(c, stream + SF_STATE);
    if state != 1 {
        return Ok(state);
    }
    let request = rw(c, stream + SF_REQUEST);
    let priority = rw(c, stream + SF_PRIORITY2);
    crate::eafile::call_adapt_set_request_priority(c, request, priority)
}

/// `u32 StreamFile_SetChannelFilter(handle, channel, filter, param, limit)` (0x3e0948):
/// installs a per-channel filter entry. Returns 0 on success (and for a channel number <= 0), a
/// nonzero value when the channel is past the table, already has a filter, the limit is not
/// -2, -1 or within the buffer count, or the stream has started; the success value is the
/// entry's table offset, as the old body left it in `v0`.
pub fn set_channel_filter(
    c: &mut Cpu,
    handle: u32,
    channel: u32,
    filter: u32,
    param: u32,
    limit: u32,
) -> Result<u32, Unwound> {
    let (stream, _) = match validate(c, handle)? {
        Ok(v) => v,
        Err(code) => return Ok(code),
    };
    if (channel as i32) <= 0 {
        return Ok(0);
    }
    let subs = rw(c, stream + SF_NSUB);
    if (subs as i32) < (channel as i32) {
        // Channel table full: report the end of the table.
        return Ok(1);
    }
    if channel == subs && (filter | param) != 0 {
        // A filter is already installed.
        return Ok(filter | param);
    }
    // The limit: a buffer count, or -1 / -2.
    let limit_i = limit as i32;
    if limit_i <= 0 && limit_i != -1 && limit_i != -2 {
        return Ok(0xffff_fffe);
    }
    if (rw(c, stream + SF_NBUF) as i32) < limit_i {
        return Ok(1);
    }
    let state = rw(c, stream + SF_STATE);
    if state != 0 {
        return Ok(state);
    }
    let offset = channel.wrapping_mul(0xc).wrapping_sub(0xc);
    let entry = rw(c, stream + SF_SUBS).wrapping_add(offset);
    ww(c, entry + 8, limit);
    ww(c, entry, filter);
    ww(c, entry + 4, param);
    Ok(offset)
}

/// `u32 StreamFile_GetChunkRequest(handle)` (0x3e15e8): the id of the first request after the
/// stream's current one that is taken (state 1) or whose ring position is in range, under the
/// stream mutex; 0 when the handle is invalid or the channel is idle.
pub fn get_chunk_request(c: &mut Cpu, handle: u32) -> Result<u32, Unwound> {
    let Ok((stream, chan)) = validate(c, handle)? else {
        return Ok(0);
    };
    if rw(c, chan + 8) == 0 {
        return Ok(0);
    }
    crate::ea_mutex::call_lock(c, stream + SF_MUTEX)?;
    let mut edge = rw(c, stream + SF_RD);
    let want = rw(c, chan + 0xc);
    let mut node = rw(c, stream + SF_REQ_HEAD);
    loop {
        let next = rw(c, node + RQ_NEXT);
        if next == 0 || rw(c, next + RQ_STATE) == 1 {
            break;
        }
        let end = rw(c, next + RQ_END);
        if crate::ea_stream_file::call_ring_in_range(c, edge, end, want)? != 0 {
            break;
        }
        node = next;
        edge = end;
    }
    crate::ea_mutex::call_unlock(c, stream + SF_MUTEX)?;
    Ok(rw(c, node + RQ_ID))
}

// ---------------------------------------------------------------------------
// Stream files: create, destroy, queue.

/// `u32 StreamFile_Create(requests, subs, buffers, block, size)` (0x3e06d8): check the
/// configuration (2 to 256 requests, 1 to 16 sub-channels, 1 to `subs` buffers, at least 6144
/// bytes left for data) and lay out the stream block, its request, filter and buffer tables in
/// `block`; returns the buffer table, or 0 when a check fails.
pub fn create(
    c: &mut Cpu,
    requests: u32,
    subs: u32,
    buffers: u32,
    block: u32,
    size: u32,
) -> Result<u32, Unwound> {
    let needed = call_adapt_calc_mem_size(c, requests, subs, buffers)?;
    let room = size.wrapping_sub(needed) as i32;
    if room < 6144 {
        return Ok(0);
    }
    if (requests as i32) < 2 || (requests as i32) >= 257 {
        return Ok(0);
    }
    if subs.wrapping_sub(1) >= 0x10 {
        return Ok(0);
    }
    if (buffers as i32) <= 0 || (subs as i32) < (buffers as i32) {
        return Ok(0);
    }
    ww(c, block + SF_MAGIC, SF_SIGNATURE);
    crate::eafile::call_adapt_mutex_init(c, block + SF_MUTEX)?;
    // The tables follow the fixed part: requests, filters, buffers; the ring after them, 64-byte
    // aligned and 0x40 further.
    let reqs = block.wrapping_add(SF_FIXED);
    let filters = reqs.wrapping_add(requests.wrapping_mul(RQ_SIZE));
    let bufs = filters.wrapping_add(subs.wrapping_mul(0xc));
    let ring = (bufs.wrapping_add(buffers << 4) & !0x3f).wrapping_add(0x40);
    ww(c, block + SF_NREQ, requests);
    ww(c, block + SF_NSUB, subs);
    ww(c, block + SF_NBUF, buffers);
    ww(c, block + SF_STATE, 0);
    ww(c, block + SF_LOW_WATER, 0);
    ww(c, block + SF_STARVED, 0);
    ww(c, block + SF_BUFFERED, 0);
    ww(c, block + SF_REQ_HEAD, 0);
    ww(c, block + SF_REQ_TAIL, 0);
    ww(c, block + SF_REQ_CANCEL, 0);
    ww(c, block + SF_RING_START, ring);
    ww(c, block + SF_RING_CUR, ring);
    ww(c, block + SF_RD, ring);
    ww(c, block + SF_PEND, ring);
    ww(c, block + SF_WR, ring);
    ww(c, block + SF_RING_END, block.wrapping_add(size));
    ww(c, block + SF_PRIORITY, 0x96);
    ww(c, block + SF_PRIORITY2, 0x32);
    ww(c, block + SF_REQS_SAVED, reqs);
    ww(c, block + SF_REQS, reqs);
    ww(c, block + SF_SUBS, filters);
    ww(c, block + SF_BUFS, bufs);
    crate::ea_mem_zero::call_mem_zero(c, block + SF_NAME, 0x100)?;
    ww(c, block + SF_FILE, 0);
    // The smallest read, by the ring size.
    let min_read = if room < 0x4000 {
        0x800
    } else if room <= 0x7fff {
        0x1000
    } else if room <= 0xffff {
        0x2000
    } else if room <= 0x1ffff {
        0x4000
    } else {
        0x8000
    };
    ww(c, block + SF_MIN_READ, min_read);
    // The request records, a free list through `RQ_NEXT` (the last one ends it).
    for i in 0..requests {
        let r = reqs.wrapping_add(i.wrapping_mul(RQ_SIZE));
        ww(c, r + RQ_ID, i);
        ww(c, r + RQ_STATE, 0);
        ww(c, r + RQ_NEXT, r.wrapping_add(RQ_SIZE));
    }
    let after = reqs.wrapping_add(requests.wrapping_mul(RQ_SIZE));
    ww(c, after.wrapping_sub(RQ_SIZE).wrapping_add(RQ_NEXT), 0);
    // The filter entries: no filter, no parameter, limit 1.
    for i in 0..subs {
        let e = filters.wrapping_add(i * 0xc);
        ww(c, e + 8, 1);
        ww(c, e, 0);
        ww(c, e + 4, 0);
    }
    // The buffer entries: the stream, the next index, nothing buffered.
    for i in 0..buffers {
        let e = bufs.wrapping_add(i << 4);
        ww(c, e + 8, 0);
        ww(c, e, block);
        ww(c, e + 4, i + 1);
    }
    Ok(rw(c, block + SF_BUFS))
}

/// `u32 StreamFile_Destroy(handle)` (0x3e0a28): cancels all requests on a stream, waits for it to
/// leave the reading state, invalidates and frees it. The result is what the old body left in
/// `v0`: the validation code, the file's close result, or the stream when it has no file.
pub fn destroy(c: &mut Cpu, handle: u32) -> Result<u32, Unwound> {
    let (stream, _) = match validate(c, handle)? {
        Ok(v) => v,
        Err(code) => return Ok(code),
    };
    call_adapt_cancel_all(c, handle)?;
    if rw(c, stream + SF_STATE) != 1 {
        ww(c, stream + SF_MAGIC, 0);
    } else {
        // Wait for the reads in flight to end (a timer callback or a job can finish them).
        let mut polls = 0u32;
        loop {
            if crate::eafile::call_adapt_thread_is_current(c, 0)? != 0 {
                call_adapt_timer_service_callbacks(c, 0)?;
            }
            crate::eafile::call_adapt_thread_yield(c, 0)?;
            if rw(c, stream + SF_STATE) != 1 {
                ww(c, stream + SF_MAGIC, 0);
                break;
            }
            polls += 1;
            if polls >= DESTROY_POLLS {
                halt(
                    c,
                    "StreamFile_Destroy: the stream never left the reading state",
                );
                return Err(Unwound);
            }
        }
    }
    crate::eafile::call_adapt_mutex_destroy(c, stream + SF_MUTEX)?;
    let file = rw(c, stream + SF_FILE);
    if file == 0 {
        return Ok(stream);
    }
    crate::eafile::call_adapt_close(c, file, 0x64)
}

/// `u32 StreamFile_QueueFile(handle, data, len, terminator)` (0x3e0d80): allocates and enqueues
/// a stream request for in-memory data (`len` bytes, or when 0 the chunks up to and including
/// the one tagged `terminator`), then starts the queue if it was idle. Returns the request's id,
/// or 0.
pub fn queue_file(
    c: &mut Cpu,
    handle: u32,
    data: u32,
    len: u32,
    terminator: u32,
) -> Result<u32, Unwound> {
    let (stream, _) = match validate(c, handle)? {
        Ok(v) => v,
        Err(_) => return Ok(0),
    };
    let req = gcall(c, STREAM_ALLOC_REQUEST, [stream])?;
    if req == 0 {
        return Ok(0);
    }
    let mut len = len;
    if len == 0 {
        // The chunks are `{tag, size, ...}`: sum their sizes through the terminator's.
        let mut p = data;
        if rw(c, data) != terminator {
            loop {
                let size = rw(c, p + 4);
                p = p.wrapping_add(size);
                len = len.wrapping_add(size);
                if rw(c, p) == terminator {
                    break;
                }
            }
        }
        len = len.wrapping_add(rw(c, p + 4));
    }
    ww(c, req + RQ_LEN, len);
    ww(c, req + RQ_SRC, data);
    ww(c, req + RQ_TERM, terminator);
    ww(c, req + RQ_KIND, 1);
    gcall(c, STREAM_ENQUEUE_REQUEST, [stream, req])?;
    crate::ea_mutex::call_lock(c, stream + SF_MUTEX)?;
    let state = rw(c, stream + SF_STATE);
    if state == 0 {
        ww(c, stream + SF_STATE, 1);
    }
    crate::ea_mutex::call_unlock(c, stream + SF_MUTEX)?;
    if state == 0 {
        gcall(c, STREAM_START_NEXT_REQUEST, [stream, 0])?;
    }
    Ok(rw(c, req + RQ_ID))
}

/// `void StreamFile_OnClose(int, int, StreamFile* st)` (0x3e0118): release the current file
/// request, then queue a fresh open of the stream's name and, when that produced a request, set
/// the stream's open callback on it.
pub fn on_close(c: &mut Cpu, st: u32) -> Result<(), Unwound> {
    let request = rw(c, st + SF_REQUEST);
    crate::eafile::call_adapt_release_request(c, request)?;
    let priority = rw(c, st + SF_PRIORITY2);
    let req = crate::eafile::call_adapt_queue_open(c, st + SF_NAME, 1, priority, st)?;
    ww(c, st + SF_REQUEST, req);
    if req != 0 {
        gcall(c, EA_FILE_SET_REQUEST_CALLBACK, [req, STREAM_ON_OPEN])?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Stream files: reading and cancelling.

/// `void StreamFile_IssueRead(StreamFile* sf, int priority)` (0x3e03d0): moves the ring's read
/// cursor past wrap / skip markers (`-1`: back to the ring's start, `-2`: skip the length in the
/// next word), frees the finished requests that no longer overlap the free space (under the
/// block's mutex), then finds room for the next read at the write cursor: before the read
/// cursor, at the end of the buffer, or by moving the pending data back to the start (64-byte
/// aligned unless memory-backed). Too little room (below the smallest read): state 2. Otherwise
/// copies from memory (source kind 1) and completes, or queues a file read with
/// `StreamFile_OnRead` as its callback.
pub fn issue_read(c: &mut Cpu, sf: u32, priority: u32) -> Result<(), Unwound> {
    // Skip the markers at the read cursor.
    let pending = rw(c, sf + SF_PEND);
    loop {
        let rd = rw(c, sf + SF_RD);
        if rd == pending {
            break;
        }
        let marker = rw(c, rd);
        if marker == 0xffff_ffff {
            let cur = rw(c, sf + SF_RING_CUR);
            ww(c, sf + SF_RD, cur);
        } else if marker == 0xffff_fffe {
            let len = rw(c, rd + 4);
            ww(c, sf + SF_RD, rd.wrapping_add(len));
        } else {
            break;
        }
    }
    // Free the oldest requests while they are done and outside the data still to be read.
    crate::ea_mutex::call_lock(c, sf + SF_MUTEX)?;
    loop {
        let node = rw(c, sf + SF_REQ_HEAD);
        let req = rw(c, node + RQ_NEXT);
        let mut free = false;
        if req != 0 && rw(c, req + RQ_STATE) != 1 {
            let rd = rw(c, sf + SF_RD);
            let wr = rw(c, sf + SF_WR);
            let last = rw(c, req + RQ_END).wrapping_sub(1);
            free = crate::ea_stream_file::call_ring_in_range(c, rd, wr, last)? == 0;
        }
        if !free {
            break;
        }
        gcall(c, STREAM_FREE_REQUEST, [sf, node])?;
    }
    crate::ea_mutex::call_unlock(c, sf + SF_MUTEX)?;
    issue_read_room(c, sf, priority)
}

/// [`issue_read`] after the unlock: find the room, then fill it (or state 2).
fn issue_read_room(c: &mut Cpu, sf: u32, priority: u32) -> Result<(), Unwound> {
    let rd = rw(c, sf + SF_RD);
    let wr = rw(c, sf + SF_WR);
    let mut room: i32;
    if wr < rd {
        // Room up to the read cursor.
        room = rd.wrapping_sub(wr).wrapping_sub(0x41) as i32;
    } else {
        // Room up to the end of the buffer.
        let end = rw(c, sf + SF_RING_END);
        let min = rw(c, sf + SF_MIN_READ);
        room = end.wrapping_sub(wr).wrapping_sub(0x40) as i32;
        if room >= min as i32 {
            return issue_read_fill(c, sf, priority, room, min);
        }
        // Not enough: move the pending data to the start, if it fits before the read cursor.
        let source = rw(c, sf + SF_SOURCE);
        let pending = rw(c, sf + SF_PEND);
        let memory = rw(c, source + RQ_KIND) == 1;
        let used = wr.wrapping_sub(pending) as i32;
        let start = rw(c, sf + SF_RING_CUR);
        let need = used.wrapping_add(1);
        let mut space = rd.wrapping_sub(start) as i32;
        if !memory {
            space = space.wrapping_sub(0x40);
        }
        if space < need {
            ww(c, sf + SF_STATE, 2);
            return Ok(());
        }
        if (used & 0x3f) == 0 || memory {
            let ring = rw(c, sf + SF_RING_START);
            ww(c, sf + SF_RING_CUR, ring);
        } else {
            // Keep the 64-byte phase: start - (used % 64 - 64).
            let rounded = if used >= 0 { used } else { used + 0x3f };
            let phase = used.wrapping_sub((rounded >> 6) << 6).wrapping_sub(0x40);
            let ring = rw(c, sf + SF_RING_START);
            ww(c, sf + SF_RING_CUR, ring.wrapping_sub(phase as u32));
        }
        let cur = rw(c, sf + SF_RING_CUR);
        ssx3_game_libc::mem::call_ea_mem_copy(c, cur, pending, used as u32)?;
        // A wrap marker where the data was.
        ww(c, pending + 4, 8);
        ww(c, pending, 0xffff_ffff);
        let cur = rw(c, sf + SF_RING_CUR);
        let rd = rw(c, sf + SF_RD);
        let new_wr = cur.wrapping_add(used as u32);
        ww(c, sf + SF_PEND, cur);
        ww(c, sf + SF_WR, new_wr);
        if rw(c, rd) == 0xffff_ffff {
            let end = rw(c, sf + SF_RING_END);
            ww(c, sf + SF_RD, cur);
            room = end.wrapping_sub(new_wr).wrapping_sub(0x40) as i32;
        } else {
            room = rd.wrapping_sub(new_wr).wrapping_sub(1) as i32;
        }
    }
    let min = rw(c, sf + SF_MIN_READ);
    if room < min as i32 {
        ww(c, sf + SF_STATE, 2);
        return Ok(());
    }
    issue_read_fill(c, sf, priority, room, min)
}

/// [`issue_read`]: `room` bytes at the write cursor: copy from memory and complete, or queue the
/// file read.
fn issue_read_fill(
    c: &mut Cpu,
    sf: u32,
    priority: u32,
    room: i32,
    min: u32,
) -> Result<(), Unwound> {
    let source = rw(c, sf + SF_SOURCE);
    if rw(c, source + RQ_KIND) == 1 {
        // From memory: up to the end of the source.
        let offset = rw(c, sf + SF_OFFSET);
        let end = rw(c, source + RQ_LEN);
        let n = if (end as i32) < (offset.wrapping_add(room as u32) as i32) {
            end.wrapping_sub(offset)
        } else {
            room as u32
        };
        ww(c, sf + SF_CHUNK, n);
        let dst = rw(c, sf + SF_WR);
        let from = rw(c, source + RQ_SRC);
        ssx3_game_libc::mem::call_ea_mem_copy(c, dst, from, n)?;
        let position = rw(c, source + RQ_SRC);
        let n = rw(c, sf + SF_CHUNK);
        ww(c, source + RQ_SRC, position.wrapping_add(n));
        gcall(c, STREAM_ON_READ, [0, 0, sf])?;
        return Ok(());
    }
    // From the file: queue the read, `StreamFile_OnRead` its callback.
    let file = rw(c, sf + SF_FILE);
    let offset = rw(c, sf + SF_OFFSET);
    let wr = rw(c, sf + SF_WR);
    ww(c, sf + SF_CHUNK, min);
    // The fifth and sixth arguments go in t0 and t1.
    c.g[T0][0] = sx(priority);
    c.g[T1][0] = sx(sf);
    let req = gcall(c, EA_FILE_QUEUE_READ, [file, offset, wr, min])?;
    ww(c, sf + SF_REQUEST, req);
    if req != 0 {
        gcall(c, EA_FILE_SET_REQUEST_CALLBACK, [req, STREAM_ON_READ])?;
    }
    Ok(())
}

/// `void StreamFile_CancelRequest(handle, request)` (0x3e0e90): cancels a queued request: a free
/// one is released, an active one is marked cancelled and the ring bytes it still holds are
/// consumed or its chunks drained.
pub fn cancel_request(c: &mut Cpu, handle: u32, request: u32) -> Result<(), Unwound> {
    let (stream, _) = match validate(c, handle)? {
        Ok(v) => v,
        Err(_) => return Ok(()),
    };
    crate::ea_mutex::call_lock(c, stream + SF_MUTEX)?;
    let req = call_adapt_lookup_request(c, stream, request)?;
    // The ring range the request covers (`from..to`) and the read cursor (`head`); none when
    // there is nothing to scan (no such request, an inactive one, or one just freed).
    let range = if req == 0 {
        None
    } else {
        let state = rw(c, req + RQ_STATE);
        if state == 4 {
            None
        } else if state == 1 {
            gcall(c, STREAM_FREE_REQUEST, [stream, req])?;
            None
        } else {
            ww(c, req + RQ_STATE, 4);
            let head = rw(c, stream + SF_RD);
            // The range starts at the read cursor for the current request, else at its end.
            let from = if req == rw(c, stream + SF_REQ_HEAD) {
                head
            } else {
                rw(c, req + RQ_END)
            };
            let next = rw(c, req + RQ_NEXT);
            let to = if next == 0 || rw(c, next + RQ_STATE) == 1 {
                rw(c, stream + SF_PEND)
            } else {
                rw(c, next + RQ_END)
            };
            Some((head, from, to))
        }
    };
    crate::ea_mutex::call_unlock(c, stream + SF_MUTEX)?;
    let Some((head, from, to)) = range else {
        return Ok(());
    };
    // Scan the buffer entries.
    if (rw(c, stream + SF_NBUF) as i32) <= 0 {
        return Ok(());
    }
    let mut i = 0u32;
    loop {
        let entry = rw(c, stream + SF_BUFS).wrapping_add(i << 4);
        i += 1;
        if (rw(c, entry + 8) as i32) > 0 {
            let want = rw(c, entry + 0xc);
            if crate::ea_stream_file::call_ring_in_range(c, head, from, want)? == 0 {
                // The buffer's position is outside this request: drain its chunks while the
                // range still holds them.
                let want = rw(c, entry + 0xc);
                if crate::ea_stream_file::call_ring_in_range(c, from, to, want)? != 0 {
                    loop {
                        let chunk = gcall(c, STREAM_GET_CHUNK, [entry])?;
                        gcall(c, STREAM_RELEASE_CHUNK, [entry, chunk])?;
                        if (rw(c, entry + 8) as i32) <= 0 {
                            break;
                        }
                        let want = rw(c, entry + 0xc);
                        if crate::ea_stream_file::call_ring_in_range(c, from, to, want)? == 0 {
                            break;
                        }
                    }
                }
            } else if from != to {
                // Consume the ring slots of this buffer between `from` and `to`.
                let id = rw(c, entry + 4) << 24;
                let mut at = from;
                loop {
                    if rw(c, at) == 0xffff_ffff {
                        at = rw(c, stream + SF_RING_CUR);
                    } else {
                        let word = rw(c, at + 4);
                        let size = word & 0x00ff_ffff;
                        if word & 0xff00_0000 == id {
                            crate::ea_mutex::call_lock(c, stream + SF_MUTEX)?;
                            let pending = rw(c, entry + 8);
                            ww(c, entry + 8, pending.wrapping_sub(size));
                            crate::ea_mutex::call_unlock(c, stream + SF_MUTEX)?;
                            gcall(c, STREAM_CONSUME_BYTES, [stream, size])?;
                            ww(c, at, 0xffff_fffe);
                            ww(c, at + 4, size);
                        }
                        at = at.wrapping_add(size);
                    }
                    if at == to {
                        break;
                    }
                }
            }
        }
        if (i as i32) >= (rw(c, stream + SF_NBUF) as i32) {
            break;
        }
    }
    Ok(())
}

/// `void StreamFile_CancelAll(handle)` (0x3e1110): cancel the requests still listed at `+0x64`
/// (state 1 or 2), free the queued ones (`+0x5c` up to `+0x60`), clear the buffer table, consume
/// the buffered bytes, turn the ring entries from the read cursor to the pending cursor into skip
/// markers, and in state 2 move the pending cursor back (padding to 64 bytes). Does nothing when
/// no request is listed.
pub fn cancel_all(c: &mut Cpu, handle: u32) -> Result<(), Unwound> {
    let (stream, _) = match validate(c, handle)? {
        Ok(v) => v,
        Err(_) => return Ok(()),
    };
    let mut req = rw(c, stream + SF_REQ_CANCEL);
    if req == 0 {
        return Ok(());
    }
    while rw(c, req + RQ_STATE).wrapping_sub(1) < 2 {
        let id = rw(c, req + RQ_ID);
        call_adapt_cancel_request(c, handle, id)?;
        req = rw(c, stream + SF_REQ_CANCEL);
    }
    while rw(c, stream + SF_REQ_HEAD) != rw(c, stream + SF_REQ_TAIL) {
        let head = rw(c, stream + SF_REQ_HEAD);
        gcall(c, STREAM_FREE_REQUEST, [stream, head])?;
    }
    let tail = rw(c, stream + SF_REQ_TAIL);
    ww(c, tail + RQ_STATE, 4);
    if (rw(c, stream + SF_NBUF) as i32) > 0 {
        let mut i = 0u32;
        loop {
            let entry = rw(c, stream + SF_BUFS).wrapping_add(i << 4);
            i += 1;
            ww(c, entry + 8, 0);
            if (i as i32) >= (rw(c, stream + SF_NBUF) as i32) {
                break;
            }
        }
    }
    let buffered = rw(c, stream + SF_BUFFERED);
    gcall(c, STREAM_CONSUME_BYTES, [stream, buffered])?;
    // Skip markers over the ring entries between the read and the pending cursors.
    let mut size = 0u32;
    let mut at = rw(c, stream + SF_RD);
    if at != rw(c, stream + SF_PEND) {
        loop {
            if rw(c, at) != 0xffff_ffff {
                size = rw(c, at + 4) & 0x00ff_ffff;
                ww(c, at, 0xffff_fffe);
                ww(c, at + 4, size);
                at = at.wrapping_add(size);
            } else {
                at = rw(c, stream + SF_RING_CUR);
            }
            if at == rw(c, stream + SF_PEND) {
                break;
            }
        }
    }
    if rw(c, stream + SF_STATE) != 2 {
        return Ok(());
    }
    if at == rw(c, stream + SF_RING_CUR) {
        let start = rw(c, stream + SF_RING_START);
        ww(c, stream + SF_PEND, start);
        let pend = rw(c, stream + SF_PEND);
        ww(c, stream + SF_RING_CUR, pend);
    } else {
        let pend = rw(c, stream + SF_PEND);
        let pad = 0x40 - (pend & 0x3f);
        let pad = if pad == 0x40 { 0 } else { pad };
        let last = pend.wrapping_sub(size);
        size = size.wrapping_add(pad);
        ww(c, last + 4, size);
        ww(c, stream + SF_PEND, pend.wrapping_add(pad));
    }
    ww(c, stream + SF_STATE, 0);
    Ok(())
}

// ---------------------------------------------------------------------------
// EA timer (second half: shutdown, ticks, deadlines, delays, callback table, video mode).

/// Rounds of a wait loop before the machine stops (a last resort: time passes every round).
const WAIT_ROUNDS: u32 = 0x0100_0000;

/// End one round of a wait loop that is not yet due: a scanline of time passes and the events
/// due by then are delivered (the timer interrupt advances the tick), as `EAFile_DelayTicks`
/// does. Past [`WAIT_ROUNDS`] the machine stops with `what`.
fn wait_round(c: &mut Cpu, rounds: &mut u32, what: &str) -> Result<(), Unwound> {
    *rounds += 1;
    if *rounds >= WAIT_ROUNDS {
        halt(c, what);
        return Err(Unwound);
    }
    pass_scanline(c, At::Here);
    Ok(())
}

/// `void EATimer_Shutdown()` (0x3e4d68): when the library tick is installed, stop it (the
/// machine's periodic call, `Hooks::tick_timer(None)`, in place of timer 1's mode, INTC 10 and
/// the kernel handler) and clear the mark.
pub fn timer_shutdown(c: &mut Cpu) {
    if rw(c, TIMER_HANDLER_ID) == 0 {
        return;
    }
    (c.hooks.tick_timer)(c, None);
    ww(c, TIMER_HANDLER_ID, 0);
}

/// `u32 EATimer_GetDelta()` (0x3e4ea8): the ticks since the previous call (the tick count is
/// remembered at `0x450dec`).
pub fn timer_get_delta(c: &mut Cpu) -> Result<u32, Unwound> {
    let last = rw(c, TIMER_DELTA_AT);
    let now = crate::ea_stream_file::call_get_ticks(c)?;
    ww(c, TIMER_DELTA_AT, now);
    Ok(now.wrapping_sub(last))
}

/// `u32 EATimer_SetDeadline(dt)` (0x3e4f08): the deadline (`0x450de8`) becomes now + `dt`; the
/// result is the deadline.
pub fn timer_set_deadline(c: &mut Cpu, dt: u32) -> Result<u32, Unwound> {
    let deadline = crate::ea_stream_file::call_get_ticks(c)?.wrapping_add(dt);
    ww(c, TIMER_DEADLINE, deadline);
    Ok(deadline)
}

/// `u32 EATimer_DeadlinePassed()` (0x3e4f80): 1 when now is at or past the deadline (a signed
/// 32-bit difference, so it survives the tick counter wrapping), else 0.
pub fn timer_deadline_passed(c: &mut Cpu) -> Result<u32, Unwound> {
    let now = crate::ea_stream_file::call_get_ticks(c)?;
    let deadline = rw(c, TIMER_DEADLINE);
    Ok(((now.wrapping_sub(deadline) as i32) >= 0) as u32)
}

/// `void EATimer_WaitDeadline()` (0x3e4f40): until the deadline has passed, run the timer
/// callbacks and yield, letting a scanline of time pass per round ([`wait_round`]).
pub fn timer_wait_deadline(c: &mut Cpu) -> Result<(), Unwound> {
    let mut rounds = 0;
    while call_adapt_timer_deadline_passed(c)? == 0 {
        call_adapt_timer_service_callbacks(c, 0)?;
        crate::eafile::call_adapt_thread_yield(c, 0)?;
        wait_round(
            c,
            &mut rounds,
            "EATimer_WaitDeadline: the deadline never passes (the tick does not advance)",
        )?;
    }
    Ok(())
}

/// `void EATimer_Delay(dt)` (0x3e4fb0): until `dt` ticks have passed, run the timer callbacks
/// and yield (the same wait as [`timer_wait_deadline`], with its own end tick).
pub fn timer_delay(c: &mut Cpu, dt: u32) -> Result<(), Unwound> {
    let end = crate::ea_stream_file::call_get_ticks(c)?.wrapping_add(dt);
    let mut rounds = 0;
    while (crate::ea_stream_file::call_get_ticks(c)?.wrapping_sub(end) as i32) < 0 {
        call_adapt_timer_service_callbacks(c, 0)?;
        crate::eafile::call_adapt_thread_yield(c, 0)?;
        wait_round(
            c,
            &mut rounds,
            "EATimer_Delay: the delay never ends (the tick does not advance)",
        )?;
    }
    Ok(())
}

/// `u32 EATimer_GetTickRate()` (0x3e5008): the cached ticks per second.
pub fn timer_get_tick_rate(c: &mut Cpu) -> u32 {
    rw(c, TIMER_TICK_RATE)
}

/// `void EAThread_DestroyThunk(thread)` (0x3e5268): `EAThread_Destroy(thread)`; its result.
pub fn thread_destroy_thunk(c: &mut Cpu, thread: u32) -> Result<u32, Unwound> {
    crate::eafile::call_adapt_thread_destroy(c, thread)
}

/// `void EATimer_ClearCallbacks()` (0x3e57d0): zero the sixteen callback records.
pub fn timer_clear_callbacks(c: &mut Cpu) -> Result<(), Unwound> {
    ssx3_game_libc::mem::call_ea_mem_set(c, TIMER_TABLE, 0, TIMER_COUNT * 0x10)?;
    Ok(())
}

/// `void EATimer_RemoveCallback(fn)` (0x3e58c8): clear the first callback record that holds
/// `function` (a free record matches a null `function`, and clearing it changes nothing).
pub fn timer_remove_callback(c: &mut Cpu, function: u32) {
    for i in 0..TIMER_COUNT {
        let e = TIMER_TABLE + 0x10 * i;
        if rw(c, e) == function {
            ww(c, e, 0);
            return;
        }
    }
}

/// `u32 EATimer_ServiceFor(ticks)` (0x3e5a10): run the timer callbacks until `ticks` ticks have
/// passed or a pass returns nonzero; that pass's result (0 when time ran out first). The tick is
/// checked before the first pass. As with [`timer_wait_deadline`], each round lets time pass.
pub fn timer_service_for(c: &mut Cpu, ticks: u32) -> Result<u32, Unwound> {
    let end = crate::ea_stream_file::call_get_ticks(c)?.wrapping_add(ticks);
    let mut result = 0;
    let mut rounds = 0;
    loop {
        let now = crate::ea_stream_file::call_get_ticks(c)?;
        if (now as i32) >= (end as i32) || result != 0 {
            return Ok(result);
        }
        result = call_adapt_timer_service_callbacks(c, 0)?;
        wait_round(
            c,
            &mut rounds,
            "EATimer_ServiceFor: the time never runs out (the tick does not advance)",
        )?;
    }
}

/// `void EATimer_SetVideoMode(mode)` (0x3e6690): the hsyncs per tick-rate measurement for the
/// mode: 1 (60 Hz) 0x3d86, 2 (PAL) 0x3d09, 3 (NTSC high) 0x7080; any other mode leaves it.
pub fn timer_set_video_mode(c: &mut Cpu, mode: i32) {
    let rate = match mode {
        1 => 0x3d86,
        2 => 0x3d09,
        3 => 0x7080,
        _ => return,
    };
    ww(c, TIMER_HBLANK_RATE, rate);
}

// ---------------------------------------------------------------------------
// Debug channels and output devices (`PRINT_*`).
//
// Eight output devices (12 bytes each: name, output function `(channel, text)`, enabled bit 0) and
// sixty-four channels (8 bytes each: name, flags: bit 0 enabled, bit 1 "real") keep their
// addresses; they are filled in on the first use.

/// The tables of the debug channels are set up (`Debug_InitChannels` ran).
const DEBUG_INIT_FLAG: u32 = 0x0045_1008;
const DEBUG_DEVICE_TABLE: u32 = 0x0045_1250;
const DEBUG_DEVICES: u32 = 8;
const DEBUG_DEVICE_SIZE: u32 = 12;
const DEV_NAME: u32 = 0;
const DEV_FUNC: u32 = 4;
const DEV_ENABLED: u32 = 8;
const DEBUG_CHANNEL_TABLE: u32 = 0x0045_0e08;
const DEBUG_CHANNELS: u32 = 64;
const CH_NAME: u32 = 0;
const CH_FLAGS: u32 = 4;
const CH_ENABLED: u32 = 1;
const CH_REAL: u32 = 2;
/// The text buffer of `Debug_VPrintf` (its stack frame is 0x2040 bytes).
const DEBUG_TEXT_FRAME: u32 = 0x2040;

fn device_entry(device: u32) -> u32 {
    DEBUG_DEVICE_TABLE.wrapping_add(device.wrapping_mul(DEBUG_DEVICE_SIZE))
}

fn channel_entry(channel: u32) -> u32 {
    DEBUG_CHANNEL_TABLE.wrapping_add(channel.wrapping_shl(3))
}

/// Set the tables up on the first use.
fn debug_ensure_init(c: &mut Cpu) -> Result<(), Unwound> {
    if rw(c, DEBUG_INIT_FLAG) == 0 {
        call_adapt_debug_init_channels(c)?;
    }
    Ok(())
}

/// Bit 0 of the channel flags becomes `enable` (a nonzero argument) for the channel at `entry`.
fn channel_set_enabled(c: &mut Cpu, entry: u32, enable: bool) {
    let flags = rw(c, entry + CH_FLAGS);
    ww(c, entry + CH_FLAGS, (flags & !CH_ENABLED) | enable as u32);
}

/// `void Debug_SetChannelFlag(device, enable)` (0x3e5a78, `PRINT_SetDeviceState`): bit 0 of
/// `enable` becomes the device's enabled bit.
pub fn debug_set_channel_flag(c: &mut Cpu, device: u32, enable: u32) {
    let e = device_entry(device) + DEV_ENABLED;
    let v = rw(c, e);
    ww(c, e, (v & !1) | (enable & 1));
}

/// `void Debug_SetChannelState(channel, enable)` (0x3e5aa8, `PRINT_SetChannelState`): channel 0
/// sets the enabled bit of all sixty-four channels, channel 1 that of the "real" channels, any
/// other number only its own channel. `enable` is a truth value (nonzero).
pub fn debug_set_channel_state(c: &mut Cpu, channel: u32, enable: u32) {
    let enable = enable != 0;
    match channel {
        0 => {
            for i in 0..DEBUG_CHANNELS {
                channel_set_enabled(c, channel_entry(i), enable);
            }
        }
        1 => {
            for i in 0..DEBUG_CHANNELS {
                let e = channel_entry(i);
                if rw(c, e + CH_FLAGS) & CH_REAL != 0 {
                    channel_set_enabled(c, e, enable);
                }
            }
        }
        _ => channel_set_enabled(c, channel_entry(channel), enable),
    }
}

/// `void Debug_InitChannels()` (0x3e5b60, `PRINT_init`): once, mark every device and channel
/// disabled, clear the name and function of devices 4..7 and the name and "real" bit of channels
/// 14..63, then enable channel 2 and output device 2.
pub fn debug_init_channels(c: &mut Cpu) -> Result<(), Unwound> {
    if rw(c, DEBUG_INIT_FLAG) != 0 {
        return Ok(());
    }
    ww(c, DEBUG_INIT_FLAG, 1);
    for d in 0..DEBUG_DEVICES {
        let e = device_entry(d) + DEV_ENABLED;
        let v = rw(c, e);
        ww(c, e, v & !1);
    }
    for i in 0..DEBUG_CHANNELS {
        let e = channel_entry(i) + CH_FLAGS;
        let v = rw(c, e);
        ww(c, e, v & !CH_ENABLED);
    }
    for d in 4..DEBUG_DEVICES {
        ww(c, device_entry(d) + DEV_NAME, 0);
        ww(c, device_entry(d) + DEV_FUNC, 0);
    }
    for i in 14..DEBUG_CHANNELS {
        let e = channel_entry(i);
        ww(c, e + CH_NAME, 0);
        let v = rw(c, e + CH_FLAGS);
        ww(c, e + CH_FLAGS, v & !CH_REAL);
    }
    call_adapt_debug_enable_channel(c, 2, 1)?;
    call_adapt_debug_enable_output(c, 2, 1)?;
    Ok(())
}

/// `void Debug_VPrintf(channel, fmt, ap)` (0x3e5c78, `PRINT_vprintf`): when the channel is
/// enabled, format `fmt` with `vsprintf` into a stack buffer and hand `(channel, text)` to every
/// enabled device that has an output function. Sets the tables up first.
pub fn debug_v_printf(c: &mut Cpu, channel: u32, fmt: u32, ap: u32) -> Result<(), Unwound> {
    debug_ensure_init(c)?;
    if rw(c, channel_entry(channel) + CH_FLAGS) & CH_ENABLED == 0 {
        return Ok(());
    }
    lend(c, DEBUG_TEXT_FRAME, |c, text| -> Result<(), Unwound> {
        crate::stdio::call_vsprintf(c, text, fmt, ap)?;
        for d in 0..DEBUG_DEVICES {
            let e = device_entry(d);
            if rw(c, e + DEV_ENABLED) & 1 == 0 {
                continue;
            }
            let function = rw(c, e + DEV_FUNC);
            if function != 0 {
                gcall(c, function, [channel, text])?;
            }
        }
        Ok(())
    })
}

/// `void Debug_Printf(channel, fmt, ...)` (0x3e5d30): the variadic argument registers (`a2`..`t3`,
/// all 64 bits) and the float argument registers (`f12`, `f14`, `f16`, `f18`) are spilled to a
/// stack frame, which is the `va_list` (at +0x50) handed to [`debug_v_printf`]'s `vsprintf`.
pub fn debug_printf(
    c: &mut Cpu,
    channel: u32,
    fmt: u32,
    ints: [u64; 6],
    floats: [u32; 4],
) -> Result<(), Unwound> {
    lend(c, 0x80, |c, sp| -> Result<(), Unwound> {
        for (i, f) in floats.iter().enumerate() {
            c.sw(sp + 0x40 + 4 * i as u32, *f as u64);
        }
        for (i, v) in ints.iter().enumerate() {
            c.sd(sp + 0x50 + 8 * i as u32, *v);
        }
        call_adapt_debug_v_printf(c, channel, fmt, sp + 0x50)?;
        Ok(())
    })
}

/// `void Debug_PrintfChannel2(fmt, ...)` (0x3e5d78): [`debug_printf`] on channel 2; the format is
/// the first argument, so the spill starts at `a1` (the `va_list` at +0x58).
pub fn debug_printf_channel2(
    c: &mut Cpu,
    fmt: u32,
    ints: [u64; 7],
    floats: [u32; 4],
) -> Result<(), Unwound> {
    lend(c, 0x90, |c, sp| -> Result<(), Unwound> {
        for (i, f) in floats.iter().enumerate() {
            c.sw(sp + 0x48 + 4 * i as u32, *f as u64);
        }
        for (i, v) in ints.iter().enumerate() {
            c.sd(sp + 0x58 + 8 * i as u32, *v);
        }
        call_adapt_debug_v_printf(c, 2, fmt, sp + 0x58)?;
        Ok(())
    })
}

/// `void Debug_EnableOutput(device, enable)` (0x3e5dc8): for a device that has an output
/// function, set the tables up and set its enabled bit; any other device is left alone.
pub fn debug_enable_output(c: &mut Cpu, device: u32, enable: u32) -> Result<(), Unwound> {
    if rw(c, device_entry(device) + DEV_FUNC) != 0 {
        debug_ensure_init(c)?;
        call_adapt_debug_set_channel_flag(c, device, enable)?;
    }
    Ok(())
}

/// `bool Debug_IsOutputEnabled(device)` (0x3e5e38): the device's enabled bit, after setting the
/// tables up.
pub fn debug_is_output_enabled(c: &mut Cpu, device: u32) -> Result<u32, Unwound> {
    debug_ensure_init(c)?;
    Ok(rw(c, device_entry(device) + DEV_ENABLED) & 1)
}

/// `void Debug_SetOutput(device, name, output)` (0x3e5e88): store the device's name and output
/// function, after setting the tables up.
pub fn debug_set_output(c: &mut Cpu, device: u32, name: u32, output: u32) -> Result<(), Unwound> {
    debug_ensure_init(c)?;
    let e = device_entry(device);
    ww(c, e + DEV_NAME, name);
    ww(c, e + DEV_FUNC, output);
    Ok(())
}

/// `void Debug_EnableChannel(channel, enable)` (0x3e5ef8): set the tables up, then
/// [`debug_set_channel_state`] (called through the table).
pub fn debug_enable_channel(c: &mut Cpu, channel: u32, enable: u32) -> Result<(), Unwound> {
    debug_ensure_init(c)?;
    call_adapt_debug_set_channel_state(c, channel, enable)?;
    Ok(())
}

/// `bool Debug_IsChannelEnabled(channel)` (0x3e5f48): bit 0 of the channel's flags, after setting
/// the tables up.
pub fn debug_is_channel_enabled(c: &mut Cpu, channel: u32) -> Result<u32, Unwound> {
    debug_ensure_init(c)?;
    Ok(rw(c, channel_entry(channel) + CH_FLAGS) & CH_ENABLED)
}

/// `void Debug_SetChannelName(channel, name)` (0x3e5f98): store the channel's name, after setting
/// the tables up.
pub fn debug_set_channel_name(c: &mut Cpu, channel: u32, name: u32) -> Result<(), Unwound> {
    debug_ensure_init(c)?;
    ww(c, channel_entry(channel) + CH_NAME, name);
    Ok(())
}

/// `void Debug_OutputDirect(device, a1, a2)` (0x3e5ff0, `PRINT_todevice`): set the tables up,
/// then call the device's output function with `(a1, a2)` when it has one.
pub fn debug_output_direct(c: &mut Cpu, device: u32, a1: u32, a2: u32) -> Result<(), Unwound> {
    debug_ensure_init(c)?;
    let function = rw(c, device_entry(device) + DEV_FUNC);
    if function != 0 {
        gcall(c, function, [a1, a2])?;
    }
    Ok(())
}

/// `void Debug_ConsoleOutput(channel, text)` (0x3e6428, `PRINT_debuggerfunc`): `printf(text)`.
pub fn debug_console_output(c: &mut Cpu, _channel: u32, text: u32) -> Result<(), Unwound> {
    gcall(c, PRINTF, [text])?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Register adapters (what the override table installs).

fn adapt_timer_service_callbacks(c: &mut Cpu) {
    let a = arg(c, 0);
    guest_ret(c, |c| timer_service_callbacks(c, a).map(Some));
}

fn adapt_file_free_request(c: &mut Cpu) {
    let a = arg(c, 0);
    guest_ret(c, |c| file_free_request(c, a).map(|_| None));
}

fn adapt_big_find_entry(c: &mut Cpu) {
    let (big, name, index, out_offset, out_size) =
        (arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3), arg(c, 4));
    guest_ret(c, |c| {
        big_find_entry(c, big, name, index, out_offset, out_size).map(Some)
    });
}

fn adapt_strchr(c: &mut Cpu) {
    let (s, ch) = (arg(c, 0), arg(c, 1));
    let v = strchr(c, s, ch);
    set_ret(c, v);
    ret(c);
}

fn adapt_on_close(c: &mut Cpu) {
    let st = arg(c, 2);
    guest_ret(c, |c| on_close(c, st).map(|_| None));
}

fn adapt_issue_read(c: &mut Cpu) {
    let (sf, priority) = (arg(c, 0), arg(c, 1));
    guest_ret(c, |c| issue_read(c, sf, priority).map(|_| None));
}

fn adapt_timer_add_callback(c: &mut Cpu) {
    let (function, mode, delay) = (arg(c, 0), arg(c, 1), arg(c, 2));
    timer_add_callback(c, function, mode, delay);
    ret(c);
}

fn adapt_lookup_request(c: &mut Cpu) {
    let (stream, handle) = (arg(c, 0), arg(c, 1));
    let v = lookup_request(c, stream, handle);
    set_ret(c, v);
    ret(c);
}

fn adapt_calc_mem_size(c: &mut Cpu) {
    adapt(c, adapt_calc_mem_size_entry)
}

fn adapt_calc_mem_size_entry(c: &mut Cpu, a: &Args) -> Done {
    let v = calc_mem_size(a.w(0), a.w(1), a.w(2));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn adapt_create(c: &mut Cpu) {
    let (requests, subs, buffers, block, size) =
        (arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3), arg(c, 4));
    guest_ret(c, |c| {
        create(c, requests, subs, buffers, block, size).map(Some)
    });
}

fn adapt_set_channel_filter(c: &mut Cpu) {
    let (handle, channel, filter, param, limit) =
        (arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3), arg(c, 4));
    guest_ret(c, |c| {
        set_channel_filter(c, handle, channel, filter, param, limit).map(Some)
    });
}

fn adapt_destroy(c: &mut Cpu) {
    let handle = arg(c, 0);
    guest_ret(c, |c| destroy(c, handle).map(Some));
}

fn adapt_set_priority(c: &mut Cpu) {
    let (handle, priority, sub) = (arg(c, 0), arg(c, 1), arg(c, 2));
    guest_ret(c, |c| set_priority(c, handle, priority, sub).map(Some));
}

fn adapt_set_low_water(c: &mut Cpu) {
    let (handle, level) = (arg(c, 0), arg(c, 1));
    guest_ret(c, |c| set_low_water(c, handle, level).map(Some));
}

fn adapt_set_starved(c: &mut Cpu) {
    let (handle, starved) = (arg(c, 0), arg(c, 1));
    guest_ret(c, |c| set_starved(c, handle, starved).map(Some));
}

fn adapt_get_channel(c: &mut Cpu) {
    let (handle, index) = (arg(c, 0), arg(c, 1));
    guest_ret(c, |c| get_channel(c, handle, index).map(Some));
}

fn adapt_get_channel_id(c: &mut Cpu) {
    let handle = arg(c, 0);
    guest_ret(c, |c| get_channel_id(c, handle).map(Some));
}

fn adapt_queue_file(c: &mut Cpu) {
    let (handle, data, len, terminator) = (arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    guest_ret(c, |c| {
        queue_file(c, handle, data, len, terminator).map(Some)
    });
}

fn adapt_cancel_request(c: &mut Cpu) {
    let (handle, request) = (arg(c, 0), arg(c, 1));
    guest_ret(c, |c| cancel_request(c, handle, request).map(|_| None));
}

fn adapt_cancel_all(c: &mut Cpu) {
    let handle = arg(c, 0);
    guest_ret(c, |c| cancel_all(c, handle).map(|_| None));
}

fn adapt_get_read_state(c: &mut Cpu) {
    let handle = arg(c, 0);
    guest_ret(c, |c| get_read_state(c, handle).map(Some));
}

fn adapt_get_buffer_size(c: &mut Cpu) {
    let handle = arg(c, 0);
    guest_ret(c, |c| get_buffer_size(c, handle).map(Some));
}

fn adapt_get_buffered_bytes(c: &mut Cpu) {
    let handle = arg(c, 0);
    guest_ret(c, |c| get_buffered_bytes(c, handle).map(Some));
}

fn adapt_get_chunk_request(c: &mut Cpu) {
    let handle = arg(c, 0);
    guest_ret(c, |c| get_chunk_request(c, handle).map(Some));
}

fn adapt_get_request_status(c: &mut Cpu) {
    let (handle, request) = (arg(c, 0), arg(c, 1));
    guest_ret(c, |c| get_request_status(c, handle, request).map(Some));
}

fn adapt_timer_shutdown(c: &mut Cpu) {
    adapt(c, adapt_timer_shutdown_entry)
}

fn adapt_timer_shutdown_entry(c: &mut Cpu, _: &Args) -> Done {
    timer_shutdown(c);
    Ok(Out::VOID)
}

fn adapt_timer_get_delta(c: &mut Cpu) {
    guest_ret(c, |c| timer_get_delta(c).map(Some));
}

fn adapt_timer_set_deadline(c: &mut Cpu) {
    let dt = arg(c, 0);
    guest_ret(c, |c| timer_set_deadline(c, dt).map(Some));
}

fn adapt_timer_wait_deadline(c: &mut Cpu) {
    guest_ret(c, |c| timer_wait_deadline(c).map(|_| None));
}

fn adapt_timer_deadline_passed(c: &mut Cpu) {
    guest_ret(c, |c| timer_deadline_passed(c).map(Some));
}

fn adapt_timer_delay(c: &mut Cpu) {
    let dt = arg(c, 0);
    guest_ret(c, |c| timer_delay(c, dt).map(|_| None));
}

fn adapt_timer_get_tick_rate(c: &mut Cpu) {
    adapt(c, adapt_timer_get_tick_rate_entry)
}

fn adapt_timer_get_tick_rate_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(timer_get_tick_rate(c)))
}

fn adapt_thread_destroy_thunk(c: &mut Cpu) {
    let thread = arg(c, 0);
    guest_ret(c, |c| thread_destroy_thunk(c, thread).map(Some));
}

fn adapt_timer_clear_callbacks(c: &mut Cpu) {
    guest_ret(c, |c| timer_clear_callbacks(c).map(|_| None));
}

fn adapt_timer_remove_callback(c: &mut Cpu) {
    adapt(c, adapt_timer_remove_callback_entry)
}

fn adapt_timer_remove_callback_entry(c: &mut Cpu, a: &Args) -> Done {
    let function = a.w(0);
    timer_remove_callback(c, function);
    Ok(Out::VOID)
}

fn adapt_timer_service_for(c: &mut Cpu) {
    let ticks = arg(c, 0);
    guest_ret(c, |c| timer_service_for(c, ticks).map(Some));
}

fn adapt_timer_set_video_mode(c: &mut Cpu) {
    adapt(c, adapt_timer_set_video_mode_entry)
}

fn adapt_timer_set_video_mode_entry(c: &mut Cpu, a: &Args) -> Done {
    let mode = a.w(0) as i32;
    timer_set_video_mode(c, mode);
    Ok(Out::VOID)
}

fn adapt_debug_set_channel_flag(c: &mut Cpu) {
    let (device, enable) = (arg(c, 0), arg(c, 1));
    debug_set_channel_flag(c, device, enable);
    ret(c);
}

fn adapt_debug_set_channel_state(c: &mut Cpu) {
    let (channel, enable) = (arg(c, 0), arg(c, 1));
    debug_set_channel_state(c, channel, enable);
    ret(c);
}

fn adapt_debug_init_channels(c: &mut Cpu) {
    guest_ret(c, |c| debug_init_channels(c).map(|_| None));
}

fn adapt_debug_v_printf(c: &mut Cpu) {
    let (channel, fmt, ap) = (arg(c, 0), arg(c, 1), arg(c, 2));
    guest_ret(c, |c| debug_v_printf(c, channel, fmt, ap).map(|_| None));
}

fn adapt_debug_printf(c: &mut Cpu) {
    let (channel, fmt) = (arg(c, 0), arg(c, 1));
    let ints = [2, 3, 4, 5, 6, 7].map(|i| arg64(c, i));
    let floats = [12, 14, 16, 18].map(|f| c.f[f]);
    guest_ret(c, |c| {
        debug_printf(c, channel, fmt, ints, floats).map(|_| None)
    });
}

fn adapt_debug_printf_channel2(c: &mut Cpu) {
    let fmt = arg(c, 0);
    let ints = [1, 2, 3, 4, 5, 6, 7].map(|i| arg64(c, i));
    let floats = [12, 14, 16, 18].map(|f| c.f[f]);
    guest_ret(c, |c| {
        debug_printf_channel2(c, fmt, ints, floats).map(|_| None)
    });
}

fn adapt_debug_enable_output(c: &mut Cpu) {
    let (device, enable) = (arg(c, 0), arg(c, 1));
    guest_ret(c, |c| debug_enable_output(c, device, enable).map(|_| None));
}

fn adapt_debug_is_output_enabled(c: &mut Cpu) {
    let device = arg(c, 0);
    guest_ret(c, |c| debug_is_output_enabled(c, device).map(Some));
}

fn adapt_debug_set_output(c: &mut Cpu) {
    let (device, name, output) = (arg(c, 0), arg(c, 1), arg(c, 2));
    guest_ret(c, |c| {
        debug_set_output(c, device, name, output).map(|_| None)
    });
}

fn adapt_debug_enable_channel(c: &mut Cpu) {
    let (channel, enable) = (arg(c, 0), arg(c, 1));
    guest_ret(c, |c| {
        debug_enable_channel(c, channel, enable).map(|_| None)
    });
}

fn adapt_debug_is_channel_enabled(c: &mut Cpu) {
    let channel = arg(c, 0);
    guest_ret(c, |c| debug_is_channel_enabled(c, channel).map(Some));
}

fn adapt_debug_set_channel_name(c: &mut Cpu) {
    let (channel, name) = (arg(c, 0), arg(c, 1));
    guest_ret(c, |c| {
        debug_set_channel_name(c, channel, name).map(|_| None)
    });
}

fn adapt_debug_output_direct(c: &mut Cpu) {
    let (device, a1, a2) = (arg(c, 0), arg(c, 1), arg(c, 2));
    guest_ret(c, |c| debug_output_direct(c, device, a1, a2).map(|_| None));
}

fn adapt_debug_console_output(c: &mut Cpu) {
    let (channel, text) = (arg(c, 0), arg(c, 1));
    guest_ret(c, |c| debug_console_output(c, channel, text).map(|_| None));
}

// ---------------------------------------------------------------------------
// Boundary tests against the generated bodies.

// ---------------------------------------------------------------------------
// The MIDI sequencer (`SNDMIDI_*`), EAC_Unpack and two path-event helpers
// (`target/gate/native/n3/list-n3-w3-ealib2.txt`).
//
// - the sequence table (`0x50a120`, sixteen records of 0x70 bytes) and the note voice table
//   (`0x50a820`, 24 records of 8 bytes) keep their addresses and layout (the sound code that is
//   still register-level reads them); the field names below are descriptive;
// - the sound library calls (`SND_*`, the sound lock, `SNDMIDI_GetSlot`) stay `gcall`s by address,
//   also `SNDMIDI_Stop` and `SNDMIDI_GetStatus` of this list;
// - the play options `SNDMIDI_NoteOn` hands `SND_Play` live in a small guest stack frame;
// - event delivery inside the loops is not reproduced (native code charges no cycles).
//
// Not reproduced on purpose: `v0` of the functions the C++ declares `void` (`SNDMIDI_NoteOn`,
// `NoteOff`, `ControlChange`, `PitchBend`), and the argument registers the old bodies left stale
// for callees that take fewer arguments.

/// The sequence table: sixteen records of 0x70 bytes.
const MIDI_SEQS: u32 = 0x0050_a120;
const MIDI_SEQ_SIZE: u32 = 0x70;
const MIDI_SEQ_COUNT: u32 = 16;
/// The note voice table: 24 records of 8 bytes.
const MIDI_VOICES: u32 = 0x0050_a820;
const MIDI_VOICE_COUNT: u32 = 24;
/// The last voice slot handed out (round robin).
const MIDI_VOICE_NEXT: u32 = 0x0044_c474;
/// The sequencer shutdown hook of the sound driver state (`sndgs + 0x1e8`).
const MIDI_RESTORE_HOOK: u32 = 0x0050_aad0;
/// `SNDMIDI_Service` (the 100 Hz client) and `SNDMIDI_Shutdown` (the shutdown hook).
const MIDI_SERVICE: u32 = 0x003b_96b8;
const MIDI_SHUTDOWN: u32 = 0x003b_9880;

// Sequence record fields.
/// Read position in the song data.
const SQ_READ: u32 = 0x08;
/// Loop start.
const SQ_LOOP: u32 = 0x0c;
/// The handle (sequence number | slot), -1 when free.
const SQ_HANDLE: u32 = 0x10;
/// Volume, 16.16.
const SQ_VOL: u32 = 0x14;
/// High half of the volume (signed).
const SQ_VOL_HI: u32 = 0x16;
/// Volume step per tick.
const SQ_FADE: u32 = 0x18;
/// Volume fade target.
const SQ_TARGET: u32 = 0x1c;
/// Base azimuth.
const SQ_AZIMUTH: u32 = 0x20;
/// Pitch multiplier.
const SQ_PITCH: u32 = 0x22;
/// Remaining loop repeats (0x7f or more: forever).
const SQ_REPEATS: u32 = 0x26;
/// State: 0 idle, 2 stopped, 3 playing, 5 paused.
const SQ_STATUS: u32 = 0x28;
/// Bank handle (16 bit) and drum bank handle (16 bit).
const SQ_BANK: u32 = 0x2c;
const SQ_DRUM_BANK: u32 = 0x2e;
/// Sixteen channel words: pan (bits 0-9), volume (10-16), bend (17-23), program (24-31).
const SQ_CHANNELS: u32 = 0x30;

// Note voice fields.
const NV_HANDLE: u32 = 0;
const NV_SEQ: u32 = 4;
const NV_CHANNEL: u32 = 5;
const NV_KEY: u32 = 6;
const NV_VELOCITY: u32 = 7;

// Callees that are still register-level (called by address).
const SND_LOCK: u32 = 0x003b_58a0;
const SND_UNLOCK: u32 = 0x003b_58d8;
#[cfg(test)]
const SND_ADD_TICK_CALLBACK: u32 = 0x003b_5910;
#[cfg(test)]
const SND_SET_VOLUME: u32 = 0x003b_85f0;
#[cfg(test)]
const SND_SET_PITCH: u32 = 0x003b_8790;
#[cfg(test)]
const SND_SET_PAN: u32 = 0x003b_8c00;
#[cfg(test)]
const SND_STOP: u32 = 0x003b_89e0;
#[cfg(test)]
const SND_HANDLE_TO_CHANNEL: u32 = 0x003b_a6e8;
#[cfg(test)]
const SND_INIT_PLAY_PARAMS: u32 = 0x003b_a020;
#[cfg(test)]
const SND_PLAY: u32 = 0x003b_6820;
#[cfg(test)]
const SND_CHANNEL_KEY_OFF: u32 = 0x003c_7138;
#[cfg(test)]
const SND_MIDI_TO_VOLUME: u32 = 0x003b_c570;
#[cfg(test)]
const SND_SET_PITCH_BEND: u32 = 0x003b_c6b8;
#[cfg(test)]
const MIDI_GET_SLOT: u32 = 0x003b_8d98;
#[cfg(test)]
const MIDI_STOP: u32 = 0x003b_9920;
#[cfg(test)]
const MIDI_GET_STATUS: u32 = 0x003b_9fc8;
const REFPACK_UNPACK: u32 = 0x003b_4740;
#[cfg(test)]
const LIBC_MEMCPY: u32 = 0x0041_605c;
const PATH_DEBUG_PRINTF: u32 = 0x003d_1658;

/// `PATHI_selectedPlayer`, `PATHI_debugFlags` and the format string of the buffer-full message.
const PATH_SELECTED_PLAYER: u32 = 0x0044_f420;
const PATH_DEBUG_FLAGS: u32 = 0x0044_f43c;
const PATH_COPY_EVENT_MESSAGE: u32 = 0x0049_5b48;

fn rb(c: &mut Cpu, a: u32) -> u8 {
    c.lbu(a) as u8
}

fn wb(c: &mut Cpu, a: u32, v: u8) {
    c.sb(a, v as u64);
}

fn rh(c: &mut Cpu, a: u32) -> u16 {
    c.lhu(a) as u16
}

fn wh(c: &mut Cpu, a: u32, v: u16) {
    c.sh(a, v as u64);
}

fn seq_addr(slot: u32) -> u32 {
    MIDI_SEQS.wrapping_add(slot.wrapping_mul(MIDI_SEQ_SIZE))
}

fn voice_addr(i: u32) -> u32 {
    MIDI_VOICES.wrapping_add(i << 3)
}

/// Whether the note voice at `v` belongs to sequence slot `slot` (a signed byte against the
/// register, as the old bodies compared).
fn voice_of(c: &mut Cpu, v: u32, slot: u32) -> bool {
    rb(c, v + NV_SEQ) as i8 as i32 == slot as i32
}

/// The channel word of the sequence record `seq` for the (signed) channel byte `chan`.
fn channel_word(c: &mut Cpu, seq: u32, chan: u8) -> u32 {
    let at = seq
        .wrapping_add(SQ_CHANNELS)
        .wrapping_add((chan as i8 as i32 as u32) << 2);
    rw(c, at)
}

/// `volume * scale >> 7` (the 32-bit multiply and the logical shift of the old bodies).
fn scaled_volume(volume: u32, scale: i32) -> u32 {
    (volume as i32).wrapping_mul(scale) as u32 >> 7
}

/// `void* EAC_Unpack(dst, src, ...)` (0x3b47f8): `RefPack_Unpack` with the same arguments;
/// its result.
pub fn eac_unpack(c: &mut Cpu, dst: u32, src: u32, a2: u32, a3: u32) -> Result<u32, Unwound> {
    gcall(c, REFPACK_UNPACK, [dst, src, a2, a3])
}

/// `int SNDI_midiupdatefade(int slot)` (0x3b8de8): step the volume fade of a sequence; stop the
/// sequence when the volume turns negative (result 1), else give every note voice of the slot
/// its channel volume times the sequence volume / 128.
pub fn midi_update_fade(c: &mut Cpu, slot: u32) -> Result<u32, Unwound> {
    let seq = seq_addr(slot);
    let fade = rw(c, seq + SQ_FADE) as i32;
    let mut vol = (rw(c, seq + SQ_VOL) as i32).wrapping_add(fade);
    ww(c, seq + SQ_VOL, vol as u32);
    let target = rw(c, seq + SQ_TARGET) as i32;
    let before_target = if fade >= 0 {
        vol < target
    } else {
        target < vol
    };
    if !before_target {
        vol = target;
        ww(c, seq + SQ_VOL, target as u32);
        ww(c, seq + SQ_FADE, 0);
    }
    if vol < 0 {
        let handle = rw(c, seq + SQ_HANDLE);
        call_adapt_midi_stop(c, handle)?;
        return Ok(1);
    }
    for i in 0..MIDI_VOICE_COUNT {
        let v = voice_addr(i);
        if !voice_of(c, v, slot) {
            continue;
        }
        let handle = rw(c, v + NV_HANDLE);
        if (handle as i32) < 0 {
            continue;
        }
        let chan = rb(c, v + NV_CHANNEL);
        let channel_volume = (channel_word(c, seq, chan) >> 10) & 0x7f;
        let high = rh(c, seq + SQ_VOL_HI) as i16 as i32;
        crate::snd::call_set_volume(c, handle, scaled_volume(channel_volume, high))?;
    }
    Ok(0)
}

/// `int SNDI_midiseqover(int slot)` (0x3b8ee8): 1 when no note voice of the slot is still
/// sounding, else 0.
pub fn midi_notes_finished(c: &mut Cpu, slot: u32) -> Result<u32, Unwound> {
    for i in 0..MIDI_VOICE_COUNT {
        let v = voice_addr(i);
        if !voice_of(c, v, slot) {
            continue;
        }
        let handle = rw(c, v + NV_HANDLE);
        if (handle as i32) < 0 {
            continue;
        }
        if (crate::snd_handles::call_handle_to_channel(c, handle)? as i32) >= 0 {
            return Ok(0);
        }
    }
    Ok(1)
}

/// `void SNDI_midiparsenoteon(slot, MIDI channel word*, ch, key)` (0x3b8f78): look (round robin
/// from the last slot handed out, 25 tries) for a note voice whose sound has ended; with none,
/// skip the velocity byte. Otherwise play the channel's patch (the drum bank on channel 9 when
/// the sequence has one) with the channel volume, velocity, azimuth, pitch and bend, and
/// remember sequence, channel, key and velocity in the voice.
pub fn midi_note_on(
    c: &mut Cpu,
    slot: u32,
    channel_state: u32,
    ch: u32,
    key: u32,
) -> Result<(), Unwound> {
    let seq = seq_addr(slot);
    let first = (rw(c, MIDI_VOICE_NEXT) as i32).wrapping_add(1);
    let end = first.wrapping_add(24);
    ww(c, MIDI_VOICE_NEXT, first as u32);
    let mut voice = None;
    let mut i = first;
    while i < end {
        let index = i.wrapping_rem(24);
        ww(c, MIDI_VOICE_NEXT, index as u32);
        let v = MIDI_VOICES.wrapping_add((index as u32) << 3);
        let handle = rw(c, v + NV_HANDLE);
        if (crate::snd_handles::call_handle_to_channel(c, handle)? as i32) < 0 {
            voice = Some(v);
            break;
        }
        i = i.wrapping_add(1);
    }
    let Some(v) = voice else {
        let pos = rw(c, seq + SQ_READ);
        ww(c, seq + SQ_READ, pos.wrapping_add(1));
        return Ok(());
    };
    // The play options (`SNDPLAYOPTS`): volume at +0, bend +1, key +2, velocity +3, azimuth +8,
    // pitch multiplier +0xc.
    let handle = lend(c, 0x40, |c, opts| -> Result<u32, Unwound> {
        crate::snd_handles::call_init_play_params(c, opts)?;
        let word = rw(c, channel_state);
        let high = rh(c, seq + SQ_VOL_HI) as i16 as i32;
        let volume = scaled_volume((word >> 10) & 0x7f, high);
        let azimuth = (((word & 0x3ff) << 6).wrapping_add(rh(c, seq + SQ_AZIMUTH) as u32)) & 0xffff;
        let pitch = rh(c, seq + SQ_PITCH);
        let pos = rw(c, seq + SQ_READ);
        let velocity = rb(c, pos);
        wb(c, opts, volume as u8);
        wb(c, opts + 3, velocity);
        wh(c, opts + 8, azimuth as u16);
        wh(c, opts + 0xc, pitch);
        wb(c, opts + 1, ((word >> 17) & 0x7f) as u8);
        let drum_bank = rh(c, seq + SQ_DRUM_BANK) as i16;
        let (bank, patch) = if ch == 9 && drum_bank >= 0 {
            wb(c, opts + 2, 0x3c);
            (drum_bank as i32 as u32, key)
        } else {
            let program = rb(c, channel_state + 3) as i8 as i32 as u32;
            wb(c, opts + 2, key as u8);
            (rh(c, seq + SQ_BANK) as i16 as i32 as u32, program)
        };
        crate::snd::call_play(c, bank, patch, opts)
    })?;
    ww(c, v + NV_HANDLE, handle);
    let pos = rw(c, seq + SQ_READ);
    let velocity = rb(c, pos);
    wb(c, v + NV_VELOCITY, velocity);
    ww(c, seq + SQ_READ, pos.wrapping_add(1));
    if (handle as i32) >= 0 {
        wb(c, v + NV_KEY, key as u8);
        wb(c, v + NV_CHANNEL, ch as u8);
        wb(c, v + NV_SEQ, slot as u8);
    }
    Ok(())
}

/// `void SNDI_midiparsenoteoff(slot, channel, key)` (0x3b9140): skip the velocity byte and key
/// off the first note voice of the sequence with that channel and key that still sounds.
pub fn midi_note_off(c: &mut Cpu, slot: u32, channel: u32, key: u32) -> Result<(), Unwound> {
    let seq = seq_addr(slot);
    let pos = rw(c, seq + SQ_READ);
    ww(c, seq + SQ_READ, pos.wrapping_add(1));
    for i in 0..MIDI_VOICE_COUNT {
        let v = voice_addr(i);
        if voice_of(c, v, slot)
            && rb(c, v + NV_CHANNEL) as i8 as i32 == channel as i32
            && rb(c, v + NV_KEY) as i8 as i32 == key as i32
            && (rb(c, v + NV_VELOCITY) as i8) >= 0
        {
            let handle = rw(c, v + NV_HANDLE);
            crate::snd_util::call_channel_key_off(c, handle)?;
            wb(c, v + NV_VELOCITY, 0xff);
            return Ok(());
        }
    }
    Ok(())
}

/// `void SNDI_midiparsecontrol(slot, MIDI channel word*, channel, controller)` (0x3b91e0):
/// controller 20 sets the loop start, 30 loops back (the value byte gives the repeat count,
/// 0x7f or more is forever), 7 sets the channel volume and 10 the channel pan and applies them
/// to the channel's note voices; others skip their value byte.
pub fn midi_control_change(
    c: &mut Cpu,
    slot: u32,
    channel_state: u32,
    channel: u32,
    controller: u32,
) -> Result<(), Unwound> {
    let seq = seq_addr(slot);
    let pos = rw(c, seq + SQ_READ);
    match controller {
        20 => {
            let start = pos.wrapping_add(1);
            ww(c, seq + SQ_READ, start);
            ww(c, seq + SQ_LOOP, start);
        }
        30 => {
            let mut repeats = rb(c, seq + SQ_REPEATS);
            if repeats >= 0x7f {
                repeats = rb(c, pos);
                wb(c, seq + SQ_REPEATS, repeats);
            }
            if repeats != 0 {
                wb(c, seq + SQ_REPEATS, repeats - 1);
                let start = rw(c, seq + SQ_LOOP);
                ww(c, seq + SQ_READ, start);
            } else {
                ww(c, seq + SQ_READ, pos.wrapping_add(1));
            }
        }
        7 => {
            let value = (rb(c, pos) & 0x7f) as u32;
            let word = rw(c, channel_state);
            ww(c, channel_state, (word & 0xfffe_03ff) | (value << 10));
            ww(c, seq + SQ_READ, pos.wrapping_add(1));
            for i in 0..MIDI_VOICE_COUNT {
                let v = voice_addr(i);
                if voice_of(c, v, slot) && rb(c, v + NV_CHANNEL) as i8 as i32 == channel as i32 {
                    let handle = rw(c, v + NV_HANDLE);
                    let volume = (rw(c, channel_state) >> 10) & 0x7f;
                    let high = rh(c, seq + SQ_VOL_HI) as i16 as i32;
                    crate::snd::call_set_volume(c, handle, scaled_volume(volume, high))?;
                }
            }
        }
        10 => {
            let value = rb(c, pos) as u32;
            ww(c, seq + SQ_READ, pos.wrapping_add(1));
            let pan = crate::snd::call_midi_to_volume(c, value)?;
            let word = rw(c, channel_state);
            ww(
                c,
                channel_state,
                (word & 0xffff_fc00) | ((pan as i32 >> 6) as u32 & 0x3ff),
            );
            for i in 0..MIDI_VOICE_COUNT {
                let v = voice_addr(i);
                if voice_of(c, v, slot) && rb(c, v + NV_CHANNEL) as i8 as i32 == channel as i32 {
                    let handle = rw(c, v + NV_HANDLE);
                    let pan = rw(c, channel_state) & 0x3ff;
                    let azimuth =
                        ((pan << 6).wrapping_add(rh(c, seq + SQ_AZIMUTH) as u32)) & 0xffff;
                    crate::snd_handles::call_set_pan(c, handle, azimuth, 0)?;
                }
            }
        }
        _ => ww(c, seq + SQ_READ, pos.wrapping_add(1)),
    }
    Ok(())
}

/// `void SNDI_midiparsepitchbend(slot, MIDI channel word*, channel, data)` (0x3b93c8): the next
/// stream byte (high) and `data` (low) make a 14-bit value; its high seven bits (value / 128)
/// become the channel's bend, which every note voice of the channel gets.
pub fn midi_pitch_bend(
    c: &mut Cpu,
    slot: u32,
    channel_state: u32,
    channel: u32,
    data: u32,
) -> Result<(), Unwound> {
    let seq = seq_addr(slot);
    let pos = rw(c, seq + SQ_READ);
    ww(c, seq + SQ_READ, pos.wrapping_add(1));
    let value = ((rb(c, pos) as i32) << 7).wrapping_add(data as i32);
    // `value / 128` (rounds toward zero).
    let rounded = if value >= 0 {
        value
    } else {
        value.wrapping_add(0x7f)
    };
    let bend = (rounded >> 7) as u32 & 0x7f;
    let word = rw(c, channel_state);
    ww(c, channel_state, (word & 0xff01_ffff) | (bend << 17));
    for i in 0..MIDI_VOICE_COUNT {
        let v = voice_addr(i);
        if voice_of(c, v, slot) && rb(c, v + NV_CHANNEL) as i8 as i32 == channel as i32 {
            let handle = rw(c, v + NV_HANDLE);
            let bend = (rw(c, channel_state) >> 17) & 0x7f;
            crate::snd_chan::call_set_pitch_bend(c, handle, bend)?;
        }
    }
    Ok(())
}

/// `int SNDmidiinit()` (0x3b97d8): under the sound lock, free the 24 note voices and the sixteen
/// sequences, register the 100 Hz client and the shutdown hook. 0.
pub fn midi_init(c: &mut Cpu) -> Result<u32, Unwound> {
    gcall(c, SND_LOCK, [])?;
    for i in 0..MIDI_VOICE_COUNT {
        let v = voice_addr(i);
        wb(c, v + NV_CHANNEL, 0xff);
        wb(c, v + NV_KEY, 0);
        wb(c, v + NV_VELOCITY, 0);
        ww(c, v + NV_HANDLE, u32::MAX);
    }
    for i in 0..MIDI_SEQ_COUNT {
        let seq = seq_addr(i);
        ww(c, seq + SQ_HANDLE, u32::MAX);
        wb(c, seq + SQ_STATUS, 0);
    }
    crate::snd::call_add_tick_callback(c, MIDI_SERVICE)?;
    ww(c, MIDI_RESTORE_HOOK, MIDI_SHUTDOWN);
    gcall(c, SND_UNLOCK, [])?;
    Ok(0)
}

/// `int SNDmidistopall()` (0x3b98c0): under the sound lock, `SNDMIDI_Stop` on each of the sixteen
/// sequences' handles. 0.
pub fn midi_stop_all(c: &mut Cpu) -> Result<u32, Unwound> {
    gcall(c, SND_LOCK, [])?;
    for i in 0..MIDI_SEQ_COUNT {
        let handle = rw(c, seq_addr(i) + SQ_HANDLE);
        call_adapt_midi_stop(c, handle)?;
    }
    gcall(c, SND_UNLOCK, [])?;
    Ok(0)
}

/// `int SNDseqstop(int handle)` (0x3b9920): stop the sequence of `handle`: every note voice of
/// its slot is stopped (a live handle runs `SND_Stop`) and freed, the slot gets status 2 and
/// handle -1. -1 when the slot is idle, 0 when stopped, the handle's (negative) slot lookup
/// result otherwise.
pub fn midi_stop(c: &mut Cpu, handle: u32) -> Result<u32, Unwound> {
    let slot = crate::snd_lookup::call_midi_get_slot(c, handle)?;
    if (slot as i32) < 0 {
        return Ok(slot);
    }
    let seq = seq_addr(slot);
    if rb(c, seq + SQ_STATUS) == 0 {
        return Ok(u32::MAX);
    }
    for i in 0..MIDI_VOICE_COUNT {
        let v = voice_addr(i);
        if !voice_of(c, v, slot) {
            continue;
        }
        let voice_handle = rw(c, v + NV_HANDLE);
        if (voice_handle as i32) >= 0 {
            crate::snd_handles::call_stop(c, voice_handle)?;
        }
        wb(c, v + NV_CHANNEL, 0xff);
        wb(c, v + NV_KEY, 0);
        wb(c, v + NV_VELOCITY, 0);
        ww(c, v + NV_HANDLE, u32::MAX);
    }
    wb(c, seq + SQ_STATUS, 2);
    ww(c, seq + SQ_HANDLE, u32::MAX);
    Ok(0)
}

/// `int SNDMIDI_pitchmult(int handle, int pitch)` (0x3b9b68): for a playing sequence whose pitch
/// multiplier differs, store it and give it to every live note voice of the slot. 0; -1 when the
/// sequence is not playing; the slot lookup's negative result for a bad handle.
pub fn midi_set_pitch(c: &mut Cpu, handle: u32, pitch: u32) -> Result<u32, Unwound> {
    let slot = crate::snd_lookup::call_midi_get_slot(c, handle)?;
    if (slot as i32) < 0 {
        return Ok(slot);
    }
    let seq = seq_addr(slot);
    if pitch == rh(c, seq + SQ_PITCH) as u32 {
        return Ok(0);
    }
    if rb(c, seq + SQ_STATUS) != 3 {
        return Ok(u32::MAX);
    }
    wh(c, seq + SQ_PITCH, pitch as u16);
    for i in 0..MIDI_VOICE_COUNT {
        let v = voice_addr(i);
        if !voice_of(c, v, slot) {
            continue;
        }
        let voice_handle = rw(c, v + NV_HANDLE);
        if (voice_handle as i32) >= 0 {
            crate::snd_handles::call_set_pitch(c, voice_handle, pitch)?;
        }
    }
    Ok(0)
}

/// `int SNDMIDI_azimuth(int handle, int pan)` (0x3b9c20): the pan twin of `midi_set_pitch`: the
/// sequence's base azimuth changes and every live note voice gets its channel's pan plus it.
pub fn midi_set_pan(c: &mut Cpu, handle: u32, pan: u32) -> Result<u32, Unwound> {
    let slot = crate::snd_lookup::call_midi_get_slot(c, handle)?;
    if (slot as i32) < 0 {
        return Ok(slot);
    }
    let seq = seq_addr(slot);
    if pan == rh(c, seq + SQ_AZIMUTH) as u32 {
        return Ok(0);
    }
    if rb(c, seq + SQ_STATUS) != 3 {
        return Ok(u32::MAX);
    }
    wh(c, seq + SQ_AZIMUTH, pan as u16);
    for i in 0..MIDI_VOICE_COUNT {
        let v = voice_addr(i);
        if !voice_of(c, v, slot) {
            continue;
        }
        let voice_handle = rw(c, v + NV_HANDLE);
        if (voice_handle as i32) >= 0 {
            let chan = rb(c, v + NV_CHANNEL);
            let channel_pan = channel_word(c, seq, chan) & 0x3ff;
            let azimuth = ((rh(c, seq + SQ_AZIMUTH) as u32) + (channel_pan << 6)) & 0xffff;
            crate::snd_handles::call_set_pan(c, voice_handle, azimuth, 0)?;
        }
    }
    Ok(0)
}

/// `int SNDseqresume(int handle)` (0x3b9dc8): under the sound lock, a paused sequence (5) plays
/// again (3); the sequence's status (`SNDMIDI_GetStatus`), or the negative slot lookup result.
pub fn midi_resume(c: &mut Cpu, handle: u32) -> Result<u32, Unwound> {
    gcall(c, SND_LOCK, [])?;
    let mut result = crate::snd_lookup::call_midi_get_slot(c, handle)?;
    if (result as i32) >= 0 {
        let seq = seq_addr(result);
        if rb(c, seq + SQ_STATUS) == 5 {
            wb(c, seq + SQ_STATUS, 3);
        }
        result = call_adapt_midi_get_status(c, handle)?;
    }
    gcall(c, SND_UNLOCK, [])?;
    Ok(result)
}

/// `int SNDseqvol(int handle, int volume)` (0x3b9e48): set the sequence volume (`volume << 16`,
/// the fade step cleared) of a playing sequence and give every live note voice of the slot its
/// channel volume times `volume` / 128. 0 (also when unchanged); -1 when not playing; the
/// negative slot lookup result.
pub fn midi_set_volume(c: &mut Cpu, handle: u32, volume: u32) -> Result<u32, Unwound> {
    let slot = crate::snd_lookup::call_midi_get_slot(c, handle)?;
    if (slot as i32) < 0 {
        return Ok(slot);
    }
    let seq = seq_addr(slot);
    let target = volume << 16;
    let unchanged = rw(c, seq + SQ_VOL) == target;
    ww(c, seq + SQ_FADE, 0);
    if unchanged {
        return Ok(0);
    }
    if rb(c, seq + SQ_STATUS) != 3 {
        return Ok(u32::MAX);
    }
    ww(c, seq + SQ_VOL, target);
    for i in 0..MIDI_VOICE_COUNT {
        let v = voice_addr(i);
        if !voice_of(c, v, slot) {
            continue;
        }
        let voice_handle = rw(c, v + NV_HANDLE);
        if (voice_handle as i32) >= 0 {
            let chan = rb(c, v + NV_CHANNEL);
            let channel_volume = (channel_word(c, seq, chan) >> 10) & 0x7f;
            crate::snd::call_set_volume(
                c,
                voice_handle,
                scaled_volume(channel_volume, volume as i32),
            )?;
        }
    }
    Ok(0)
}

/// `int SNDseqautovol(int handle, int frames, int volume)` (0x3b9f38): fade a playing sequence
/// to `volume << 16` in `frames` steps (at least 1): target at +0x1c, step `(target - current) /
/// frames` at +0x18. 0, or the negative slot lookup result.
pub fn midi_fade_volume(
    c: &mut Cpu,
    handle: u32,
    frames: u32,
    volume: u32,
) -> Result<u32, Unwound> {
    let slot = crate::snd_lookup::call_midi_get_slot(c, handle)?;
    if (slot as i32) < 0 {
        return Ok(slot);
    }
    let seq = seq_addr(slot);
    if rb(c, seq + SQ_STATUS) != 3 {
        return Ok(0);
    }
    let current = rw(c, seq + SQ_VOL) as i32;
    let target = volume << 16;
    let frames = if (frames as i32) > 0 {
        frames as i32
    } else {
        1
    };
    ww(c, seq + SQ_TARGET, target);
    let step = (target as i32).wrapping_sub(current) / frames;
    ww(c, seq + SQ_FADE, step as u32);
    Ok(0)
}

/// `int SNDseqstatus(int handle)` (0x3b9fc8): the sequence's status byte, 6 for a playing one
/// that is fading, or the negative slot lookup result.
pub fn midi_get_status(c: &mut Cpu, handle: u32) -> Result<u32, Unwound> {
    let slot = crate::snd_lookup::call_midi_get_slot(c, handle)?;
    if (slot as i32) < 0 {
        return Ok(slot);
    }
    let seq = seq_addr(slot);
    let status = rb(c, seq + SQ_STATUS) as i8 as i32 as u32;
    if status != 3 {
        return Ok(status);
    }
    Ok(if rw(c, seq + SQ_FADE) != 0 { 6 } else { 3 })
}

/// `unsigned PATHI_copyevent(void* event)` (0x3d2068): copy a path event after the events the
/// sixteen slots of the selected player already hold in its event buffer (`player + 0x11c` to
/// `player + 0x91c`); its address, or 0 (with a message when the debug flags ask) when it does
/// not fit.
pub fn path_copy_event(c: &mut Cpu, event: u32) -> Result<u32, Unwound> {
    let player = rw(c, PATH_SELECTED_PLAYER);
    let limit = player.wrapping_add(0x91c);
    let slots = player.wrapping_add(0xdc);
    let mut cur = player.wrapping_add(0x11c);
    let size = ((rh(c, event + 0xe) as u32 & 0x3f) << 4) + 0x10;
    for i in 0..16 {
        let held = rw(c, slots + 4 * i);
        if (cur..limit).contains(&held) {
            cur = cur.wrapping_add(((rh(c, held + 0xe) as u32 & 0x3f) << 4) + 0x10);
        }
    }
    if cur.wrapping_add(size) < limit {
        ssx3_game_lib::memory::call_memcpy_a(c, cur, event, size)?;
        return Ok(cur);
    }
    if rw(c, PATH_DEBUG_FLAGS) & 0x120 != 0 {
        gcall(
            c,
            PATH_DEBUG_PRINTF,
            [PATH_COPY_EVENT_MESSAGE, size, limit.wrapping_sub(cur)],
        )?;
    }
    Ok(0)
}

/// `int PATHI_isPendingItemSkipped(void* event, int itemType)` (0x3d2138): bit 26 of the word at
/// +8 of the first item of type `item_type` (byte +9) in the first pending event of the selected
/// player (sixteen slots at `player + 0xdc`) with the same number (byte +0xc) as `event`; 0 when
/// there is none.
pub fn pending_item_flag(c: &mut Cpu, event: u32, item_type: u32) -> u32 {
    let player = rw(c, PATH_SELECTED_PLAYER);
    let slots = player.wrapping_add(0xdc);
    for i in 0..16 {
        let pending = rw(c, slots + 4 * i);
        if pending == 0 || rb(c, pending + 0xc) != rb(c, event + 0xc) {
            continue;
        }
        let count = rh(c, pending + 0xe) as u32 & 0x3f;
        for j in 0..count {
            let item = pending.wrapping_add(0x10 + 0x10 * j);
            if rb(c, item + 9) as u32 == item_type {
                return (rw(c, item + 8) >> 26) & 1;
            }
        }
    }
    0
}

fn adapt_eac_unpack(c: &mut Cpu) {
    let (dst, src, a2, a3) = (arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    guest_ret(c, |c| eac_unpack(c, dst, src, a2, a3).map(Some));
}

fn adapt_midi_update_fade(c: &mut Cpu) {
    let slot = arg(c, 0);
    guest_ret(c, |c| midi_update_fade(c, slot).map(Some));
}

fn adapt_midi_notes_finished(c: &mut Cpu) {
    let slot = arg(c, 0);
    guest_ret(c, |c| midi_notes_finished(c, slot).map(Some));
}

fn adapt_midi_note_on(c: &mut Cpu) {
    let (slot, state, ch, key) = (arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    guest_ret(c, |c| midi_note_on(c, slot, state, ch, key).map(|_| None));
}

fn adapt_midi_note_off(c: &mut Cpu) {
    let (slot, channel, key) = (arg(c, 0), arg(c, 1), arg(c, 2));
    guest_ret(c, |c| midi_note_off(c, slot, channel, key).map(|_| None));
}

fn adapt_midi_control_change(c: &mut Cpu) {
    let (slot, state, channel, controller) = (arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    guest_ret(c, |c| {
        midi_control_change(c, slot, state, channel, controller).map(|_| None)
    });
}

fn adapt_midi_pitch_bend(c: &mut Cpu) {
    let (slot, state, channel, data) = (arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    guest_ret(c, |c| {
        midi_pitch_bend(c, slot, state, channel, data).map(|_| None)
    });
}

fn adapt_midi_init(c: &mut Cpu) {
    guest_ret(c, |c| midi_init(c).map(Some));
}

fn adapt_midi_stop_all(c: &mut Cpu) {
    guest_ret(c, |c| midi_stop_all(c).map(Some));
}

fn adapt_midi_stop(c: &mut Cpu) {
    let handle = arg(c, 0);
    guest_ret(c, |c| midi_stop(c, handle).map(Some));
}

fn adapt_midi_set_pitch(c: &mut Cpu) {
    let (handle, pitch) = (arg(c, 0), arg(c, 1));
    guest_ret(c, |c| midi_set_pitch(c, handle, pitch).map(Some));
}

fn adapt_midi_set_pan(c: &mut Cpu) {
    let (handle, pan) = (arg(c, 0), arg(c, 1));
    guest_ret(c, |c| midi_set_pan(c, handle, pan).map(Some));
}

fn adapt_midi_resume(c: &mut Cpu) {
    let handle = arg(c, 0);
    guest_ret(c, |c| midi_resume(c, handle).map(Some));
}

fn adapt_midi_set_volume(c: &mut Cpu) {
    let (handle, volume) = (arg(c, 0), arg(c, 1));
    guest_ret(c, |c| midi_set_volume(c, handle, volume).map(Some));
}

fn adapt_midi_fade_volume(c: &mut Cpu) {
    let (handle, frames, volume) = (arg(c, 0), arg(c, 1), arg(c, 2));
    guest_ret(c, |c| midi_fade_volume(c, handle, frames, volume).map(Some));
}

fn adapt_midi_get_status(c: &mut Cpu) {
    let handle = arg(c, 0);
    guest_ret(c, |c| midi_get_status(c, handle).map(Some));
}

fn adapt_path_copy_event(c: &mut Cpu) {
    let event = arg(c, 0);
    guest_ret(c, |c| path_copy_event(c, event).map(Some));
}

fn adapt_pending_item_flag(c: &mut Cpu) {
    let (event, item_type) = (arg(c, 0), arg(c, 1));
    let v = pending_item_flag(c, event, item_type);
    set_ret(c, v);
    ret(c);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map};
    use crate::difftest::{DATA, Rng, fill};

    // -- gated fakes of the register-level callees -------------------------------------------
    //
    // Every callee of these functions is faked while the gate word holds the magic (the function
    // table and the override slots reach the fake from both the old and the typed side). A fake
    // logs its call (the boundary oracle compares it) and answers from a per-callee script
    // (`[count, next, values...]`, cycled) or, without one, the oracle's call-index hash.
    // `StreamFile_Validate` answers from the fixture (`VALID`) and writes its two results;
    // a few callees also change the RAM the old body's loops wait on (see `fake_call`).

    const GATE: u32 = DATA + 0xb_0000;
    const MAGIC: u32 = 0x6561_1b05;
    /// The result word `keep_result` stores, the fake behaviour flags, whether `Validate`
    /// fails, the stream and channel it reports, and the word `EAThread_Yield` clears.
    const RESULT: u32 = GATE + 4;
    const FLAGS: u32 = GATE + 8;
    const VALID: u32 = GATE + 0xc;
    const V_STREAM: u32 = GATE + 0x10;
    const V_CHAN: u32 = GATE + 0x14;
    const YIELD_CLEARS: u32 = GATE + 0x18;
    const SCRIPTS: u32 = GATE + 0x100;
    /// `StreamFile_CancelRequest` finishes the request listed at `stream+0x64`.
    const F_CANCEL_DONE: u32 = 1;
    /// `StreamFile_FreeRequest` advances the request list head.
    const F_FREE_ADVANCES: u32 = 2;

    const CALLEES: [u32; 66] = [
        STREAM_VALIDATE,
        STREAM_RING_IN_RANGE,
        STREAM_CONSUME_BYTES,
        STREAM_ALLOC_REQUEST,
        STREAM_ENQUEUE_REQUEST,
        STREAM_LOOKUP_REQUEST,
        STREAM_FREE_REQUEST,
        STREAM_START_NEXT_REQUEST,
        STREAM_CALC_MEM_SIZE,
        STREAM_SET_STARVED,
        STREAM_CANCEL_REQUEST,
        STREAM_CANCEL_ALL,
        STREAM_GET_CHUNK,
        STREAM_RELEASE_CHUNK,
        STREAM_ON_READ,
        EA_FILE_RELEASE_REQUEST,
        EA_FILE_QUEUE_OPEN,
        EA_FILE_QUEUE_READ,
        EA_FILE_SET_REQUEST_CALLBACK,
        EA_FILE_SET_REQUEST_PRIORITY,
        EA_FILE_CLOSE,
        EA_MUTEX_INIT,
        EA_MUTEX_DESTROY,
        EA_MUTEX_LOCK,
        EA_MUTEX_UNLOCK,
        EA_MEM_ZERO,
        EA_MEM_SET,
        EA_MEM_COPY,
        EA_THREAD_YIELD,
        EA_THREAD_IS_CURRENT,
        EA_TIMER_SERVICE_CALLBACKS,
        BIG_GET_TYPE,
        BIG_GET_HEADER_SIZE,
        BIG_GET_FOOTER,
        EA_FILE_STR_ICMP,
        STRLEN,
        EA_TIMER_GET_TICKS,
        EA_TIMER_DEADLINE_PASSED,
        EA_THREAD_DESTROY,
        VSPRINTF,
        PRINTF,
        DEBUG_INIT_CHANNELS,
        DEBUG_ENABLE_CHANNEL,
        DEBUG_ENABLE_OUTPUT,
        DEBUG_SET_CHANNEL_FLAG,
        DEBUG_SET_CHANNEL_STATE,
        DEBUG_VPRINTF,
        REFPACK_UNPACK,
        MIDI_GET_SLOT,
        SND_LOCK,
        SND_UNLOCK,
        SND_ADD_TICK_CALLBACK,
        SND_SET_VOLUME,
        SND_SET_PITCH,
        SND_SET_PAN,
        SND_STOP,
        SND_HANDLE_TO_CHANNEL,
        SND_INIT_PLAY_PARAMS,
        SND_PLAY,
        SND_CHANNEL_KEY_OFF,
        SND_MIDI_TO_VOLUME,
        SND_SET_PITCH_BEND,
        MIDI_STOP,
        MIDI_GET_STATUS,
        LIBC_MEMCPY,
        PATH_DEBUG_PRINTF,
    ];

    fn script_slot(addr: u32) -> u32 {
        CALLEES.iter().position(|a| *a == addr).unwrap_or(0) as u32
    }

    /// Give callee `addr` the results `vals` (cycled).
    fn script(c: &mut Cpu, addr: u32, vals: &[u32]) {
        assert!(vals.len() <= 14);
        let base = SCRIPTS + script_slot(addr) * 0x40;
        c.bus.write32(base, vals.len() as u32);
        c.bus.write32(base + 4, 0);
        for (i, v) in vals.iter().enumerate() {
            c.bus.write32(base + 8 + 4 * i as u32, *v);
        }
    }

    fn fake_call(c: &mut Cpu, addr: u32) {
        let ra = c.g[RA][0] as u32;
        let (a0, a1, a2) = (c.g[A0][0] as u32, c.g[A1][0] as u32, c.g[A2][0] as u32);
        fakes::fake(c, addr, ra);
        let base = SCRIPTS + script_slot(addr) * 0x40;
        let n = c.bus.read32(base);
        if n != 0 {
            let i = c.bus.read32(base + 4);
            c.bus.write32(base + 4, i.wrapping_add(1));
            let v = c.bus.read32(base + 8 + 4 * (i % n));
            c.g[V0][0] = sx(v);
        }
        let flags = c.bus.read32(FLAGS);
        match addr {
            STREAM_VALIDATE => {
                let bad = c.bus.read32(VALID);
                if bad == 0 {
                    let stream = c.bus.read32(V_STREAM);
                    let chan = c.bus.read32(V_CHAN);
                    c.bus.write32(a1, stream);
                    c.bus.write32(a2, chan);
                }
                c.g[V0][0] = sx(bad);
            }
            STREAM_CANCEL_REQUEST if (flags & F_CANCEL_DONE) != 0 => {
                let stream = c.bus.read32(V_STREAM);
                let req = c.bus.read32(stream + SF_REQ_CANCEL);
                c.bus.write32(req + RQ_STATE, 3);
            }
            STREAM_FREE_REQUEST if (flags & F_FREE_ADVANCES) != 0 => {
                let head = c.bus.read32(a0 + SF_REQ_HEAD);
                let next = c.bus.read32(head + RQ_NEXT);
                c.bus.write32(a0 + SF_REQ_HEAD, next);
            }
            DEBUG_VPRINTF => {
                // The spilled variadic registers (the frame below the va_list), copied where
                // the oracle compares them.
                for i in 0..c.bus.read32(SPILL_LEN) / 4 {
                    let w = c.bus.read32(a2.wrapping_sub(0x10).wrapping_add(4 * i));
                    c.bus.write32(SPILL + 4 * i, w);
                }
            }
            EA_THREAD_YIELD => {
                let w = c.bus.read32(YIELD_CLEARS);
                if w != 0 {
                    c.bus.write32(w, 0);
                }
            }
            _ => {}
        }
    }

    fn gated<const A: u32>(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c);
        }
        fake_call(c, A)
    }

    macro_rules! hook_all {
        ($(($addr:literal, $shard:ident, $slot:ident)),* $(,)?) => {
            fn hook_all() {
                $( fakes::hook(
                    ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                    gated::<$addr>); )*
            }
        };
    }

    hook_all! {
        (0x003d_fbd0, s14, OVERRIDE_003DFBD0),
        (0x003d_fc08, s14, OVERRIDE_003DFC08),
        (0x003d_fc48, s14, OVERRIDE_003DFC48),
        (0x003d_fcd8, s14, OVERRIDE_003DFCD8),
        (0x003d_fd58, s14, OVERRIDE_003DFD58),
        (0x003d_fdd0, s14, OVERRIDE_003DFDD0),
        (0x003d_fe18, s14, OVERRIDE_003DFE18),
        (0x003e_0270, s14, OVERRIDE_003E0270),
        (0x003e_06b0, s14, OVERRIDE_003E06B0),
        (0x003e_0b98, s14, OVERRIDE_003E0B98),
        (0x003e_0e90, s14, OVERRIDE_003E0E90),
        (0x003e_1110, s14, OVERRIDE_003E1110),
        (0x003e_12e0, s14, OVERRIDE_003E12E0),
        (0x003e_13e8, s14, OVERRIDE_003E13E8),
        (0x003e_0170, s14, OVERRIDE_003E0170),
        (0x003d_d310, s14, OVERRIDE_003DD310),
        (0x003d_d4e8, s14, OVERRIDE_003DD4E8),
        (0x003d_d648, s14, OVERRIDE_003DD648),
        (0x003d_cf70, s14, OVERRIDE_003DCF70),
        (0x003d_cfc0, s14, OVERRIDE_003DCFC0),
        (0x003d_eca0, s14, OVERRIDE_003DECA0),
        (0x003e_5698, s14, OVERRIDE_003E5698),
        (0x003e_56e0, s14, OVERRIDE_003E56E0),
        (0x003e_5700, s14, OVERRIDE_003E5700),
        (0x003e_5760, s14, OVERRIDE_003E5760),
        (0x003e_6220, s14, OVERRIDE_003E6220),
        (0x003e_6448, s14, OVERRIDE_003E6448),
        (0x003e_6574, s14, OVERRIDE_003E6574),
        (0x003e_5398, s14, OVERRIDE_003E5398),
        (0x003e_5440, s14, OVERRIDE_003E5440),
        (0x003e_5928, s14, OVERRIDE_003E5928),
        (0x003e_2500, s14, OVERRIDE_003E2500),
        (0x003e_2580, s14, OVERRIDE_003E2580),
        (0x003e_2610, s14, OVERRIDE_003E2610),
        (0x003e_2490, s14, OVERRIDE_003E2490),
        (0x0041_6810, s15, OVERRIDE_00416810),
        (0x003e_4e98, s14, OVERRIDE_003E4E98),
        (0x003e_4f80, s14, OVERRIDE_003E4F80),
        (0x003e_51a0, s14, OVERRIDE_003E51A0),
        (0x0041_86c8, s15, OVERRIDE_004186C8),
        (0x0041_75c8, s15, OVERRIDE_004175C8),
        (0x003e_5b60, s14, OVERRIDE_003E5B60),
        (0x003e_5ef8, s14, OVERRIDE_003E5EF8),
        (0x003e_5dc8, s14, OVERRIDE_003E5DC8),
        (0x003e_5a78, s14, OVERRIDE_003E5A78),
        (0x003e_5aa8, s14, OVERRIDE_003E5AA8),
        (0x003e_5c78, s14, OVERRIDE_003E5C78),
        (0x003b_4740, s13, OVERRIDE_003B4740),
        (0x003b_8d98, s13, OVERRIDE_003B8D98),
        (0x003b_58a0, s13, OVERRIDE_003B58A0),
        (0x003b_58d8, s13, OVERRIDE_003B58D8),
        (0x003b_5910, s13, OVERRIDE_003B5910),
        (0x003b_85f0, s13, OVERRIDE_003B85F0),
        (0x003b_8790, s13, OVERRIDE_003B8790),
        (0x003b_8c00, s13, OVERRIDE_003B8C00),
        (0x003b_89e0, s13, OVERRIDE_003B89E0),
        (0x003b_a6e8, s13, OVERRIDE_003BA6E8),
        (0x003b_a020, s13, OVERRIDE_003BA020),
        (0x003b_6820, s13, OVERRIDE_003B6820),
        (0x003c_7138, s13, OVERRIDE_003C7138),
        (0x003b_c570, s13, OVERRIDE_003BC570),
        (0x003b_c6b8, s13, OVERRIDE_003BC6B8),
        (0x003b_9920, s13, OVERRIDE_003B9920),
        (0x003b_9fc8, s13, OVERRIDE_003B9FC8),
        (0x0041_605c, s15, OVERRIDE_0041605C),
        (0x003d_1658, s14, OVERRIDE_003D1658),
    }

    /// Every call of the old body is compared as it is.
    fn map(_: &mut Cpu, _: &[u64; 7]) -> Map {
        Map::Keep
    }

    /// The result in `v0` goes to RAM, so the oracle compares it.
    fn keep_result(c: &mut Cpu) {
        let v = c.g[V0][0] as u32;
        c.bus.write32(RESULT, v);
    }

    /// One test: the typed adapter against the generated body; `$ret` says whether the function
    /// returns a value to compare.
    macro_rules! typed_test {
        ($test:ident, $old:path, $typed:ident, $seeds:expr, $ret:expr, $setup:expr) => {
            #[test]
            fn $test() {
                fn typed(c: &mut Cpu) {
                    $typed(c);
                    if $ret {
                        keep_result(c);
                    }
                }
                fakes::boundary_mapped(typed, $seeds, &$setup, map, &[]);
            }
        };
    }

    /// A test machine with the fakes hooked and open, `StreamFile_Validate` answering with the
    /// stream [`ST`] and the channel [`CH`], no scripts.
    fn base(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, entry as u64, 0);
        hook_all();
        c.bus.write32(GATE, MAGIC);
        for slot in 0..CALLEES.len() as u32 {
            c.bus.write32(SCRIPTS + slot * 0x40, 0);
        }
        c.bus.write32(FLAGS, 0);
        c.bus.write32(VALID, 0);
        c.bus.write32(V_STREAM, ST);
        c.bus.write32(V_CHAN, CH);
        c.bus.write32(YIELD_CLEARS, 0);
        c.bus.write32(SPILL_LEN, 0);
        c.pc = entry;
        r
    }

    /// The stream block, a channel entry, the request records, the buffer table and the ring.
    const ST: u32 = DATA + 0x2000;
    const CH: u32 = DATA + 0x3000;
    const REQS: u32 = DATA + 0x4000;
    const BUFS: u32 = DATA + 0x5000;
    const SRC: u32 = DATA + 0x8000;
    const RB: u32 = DATA + 0x1_0000;

    /// 0x5a5a_0000 + n words: a pattern the code under test must not disturb.
    fn pattern(c: &mut Cpu, addr: u32, words: u32) {
        for i in 0..words {
            c.bus.write32(addr + 4 * i, 0x5a5a_0000 + i);
        }
    }

    fn put(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// A stream with the pattern in its first 0x200 bytes.
    fn stream(c: &mut Cpu) {
        pattern(c, ST, 0x80);
        pattern(c, CH, 0x10);
    }

    // EATimer_ServiceCallbacks: free entries, entries not yet due, due ones, already running
    // ones, each of the sixteen entries; the callbacks' results OR'ed.
    #[test]
    fn timer_service_callbacks_matches() {
        fn typed(c: &mut Cpu) {
            adapt_timer_service_callbacks(c);
            keep_result(c);
        }
        fakes::boundary_mapped(
            typed,
            48,
            &|c, seed| {
                let mut r = base(c, seed, 0x003e_5928);
                let now = 100 + seed;
                put(c, TIMER_NOW, now);
                put(c, TIMER_SERVICED_AT, 0x5555);
                for i in 0..TIMER_COUNT {
                    let e = TIMER_TABLE + 0x10 * i;
                    let k = r.next_u32();
                    let function = if k % 4 == 0 {
                        0
                    } else {
                        fakes::FAKE + 0x20 * (i + 1)
                    };
                    put(c, e, function);
                    put(c, e + 4, 1 + (k >> 4) % 7);
                    put(c, e + 8, now.wrapping_add(((k >> 8) % 7).wrapping_sub(3)));
                    put(c, e + 0xc, ((k >> 12) % 4 == 0) as u32);
                }
                c.g[A0][0] = (0x1234 + seed) as u64;
            },
            map,
            &[],
        );
    }

    // EATimer_AddCallback: mode -1, 0 and other; a function already in the table (replaced,
    // also after a free entry), a free entry (first, or after skipping as many as adds in
    // progress), a full table (nothing added); adds in progress 0 to 3.
    typed_test!(
        timer_add_callback_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_timer_add_callback,
        96,
        false,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003e_57f8);
            put(c, TIMER_NOW, 500 + seed);
            put(c, TIMER_ADDING, seed % 4);
            let function = 0x0030_0000 + 0x10 * (seed % 5);
            let occupied = (seed / 4) % 4;
            for i in 0..TIMER_COUNT {
                let e = TIMER_TABLE + 0x10 * i;
                let held = match occupied {
                    // The first entries taken, the rest free.
                    0 => (i < 3) as u32 * (0x0040_0000 + i),
                    // Full table, the function not in it.
                    1 => 0x0040_0000 + i,
                    // The function at entry 5, free entries before it.
                    2 => {
                        if i == 5 {
                            function
                        } else if i < 2 {
                            0x0040_0000 + i
                        } else {
                            0
                        }
                    }
                    // Full table with the function at entry 9.
                    _ => {
                        if i == 9 {
                            function
                        } else {
                            0x0040_0000 + i
                        }
                    }
                };
                put(c, e, held);
                put(c, e + 4, r.next_u32());
                put(c, e + 8, r.next_u32());
                put(c, e + 0xc, r.next_u32());
            }
            c.g[A0][0] = function as u64;
            c.g[A1][0] = [u64::MAX, 0, 3][(seed / 16 % 3) as usize];
            c.g[A2][0] = (seed / 48 * 10 + 7) as u64;
        }
    );

    // EAFile_FreeRequest: the mutex, the clear and the unlock, in order.
    typed_test!(
        file_free_request_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_file_free_request,
        4,
        false,
        |c: &mut Cpu, seed: u32| {
            base(c, seed, 0x003d_e7b0);
            pattern(c, DATA + 0x4000, 0x20);
            c.g[A0][0] = (DATA + 0x4000 + 4 * seed) as u64;
        }
    );

    const BIG: u32 = DATA + 0x1000;

    // EAFile_BigFindEntry: archive types BIGF (4/4), C0FB (3/3), `BIG<digit>` with digits 4
    // (4/4), 5 (5/4) and 7 (7/4: the offset keeps its low 32 bits), 2 (2/2) and 0 (no widths), an
    // unknown type (defaults); a footer or none; by name found at entry 0..3 or not found; by index
    // found at 0..3 or past the end; an archive without entries; null or set out pointers (not found writes 0 through them),
    // and only the size pointer set.
    typed_test!(
        big_find_entry_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_big_find_entry,
        384,
        true,
        big_fixture
    );

    /// An archive of four entries for [`big_find_entry_matches`], by the seed's digits.
    fn big_fixture(c: &mut Cpu, seed: u32) {
        let mut r = base(c, seed, 0x003e_2768);
        // (type, digit, offset width, size width, directory start)
        let kinds: [(u32, u8, u32, u32, u32); 8] = [
            (2, b'x', 4, 4, 0x10),
            (1, b'x', 3, 3, 6),
            (3, b'4', 4, 4, 0x10),
            (3, b'5', 5, 4, 0x10),
            (3, b'7', 7, 4, 0x10),
            (3, b'2', 2, 2, 0x10),
            (3, b'0', 0, 0, 0x10),
            (5, b'x', 4, 4, 0x10),
        ];
        let (kind, digit, w_off, w_size, start) = kinds[(seed % 8) as usize];
        let by_name = seed / 8 % 2 == 0;
        let found_at = seed / 16 % 6; // 4: not found, 5: no entries
        let footer = if seed / 96 % 2 == 0 { 0 } else { 8 };
        let outs = seed / 192 % 2 == 0;
        let n = if found_at == 5 { 0 } else { 4u32 };
        // What a store through a null pointer would change.
        c.bus.write32(0, 0x1357_9bdf);
        let name_len = 3u32;
        let entry = w_off + w_size + name_len + 1;
        // Header: signature words, the digit, then the entries with random fields.
        fill(c, &mut r, BIG, 8);
        c.bus.write8(BIG + 3, digit);
        for i in 0..n {
            let at = BIG + start + i * entry;
            for b in 0..w_off + w_size {
                c.bus.write8(at + b, r.next_u32() as u8);
            }
            for b in 0..name_len {
                c.bus.write8(at + w_off + w_size + b, b'a' + (i + b) as u8);
            }
            c.bus.write8(at + w_off + w_size + name_len, 0);
        }
        script(c, BIG_GET_FOOTER, &[footer]);
        script(c, BIG_GET_HEADER_SIZE, &[start + n * entry + footer]);
        script(c, BIG_GET_TYPE, &[kind]);
        let mut icmp = vec![1u32; found_at.min(4) as usize];
        icmp.push(if found_at < n { 0 } else { 1 });
        script(c, EA_FILE_STR_ICMP, &icmp);
        script(c, STRLEN, &[name_len]);
        let out = DATA + 0x6000;
        pattern(c, out, 4);
        c.g[A0][0] = BIG as u64;
        c.g[A1][0] = if by_name { (DATA + 0x1800) as u64 } else { 0 };
        c.g[A2][0] = found_at as u64;
        c.g[A3][0] = if outs { out as u64 } else { 0 };
        c.g[T0][0] = if outs || seed % 3 == 0 {
            (out + 4) as u64
        } else {
            0
        };
    }

    /// The value form against the pointer form without a size pointer, over the same archives.
    #[test]
    fn big_find_entry_value_matches_pointer() {
        const OUT: u32 = DATA + 0x6000;
        fn owned(c: &mut Cpu) {
            let (big, name, index) = (arg(c, 0), arg(c, 1), arg(c, 2));
            let entry = big_find_entry_value(c, big, name, index).unwrap();
            c.bus.write32(OUT, entry.offset);
            c.bus.write32(RESULT, entry.name);
        }
        let fixture = |c: &mut Cpu, seed| {
            fakes::may_not_return();
            big_fixture(c, seed)
        };
        fakes::boundary_mapped(owned, 384, &fixture, map, &[]);
    }

    // strchr: every alignment of the string (16-byte aligned: the quad scan; 8-byte aligned:
    // the double scan; others: bytes), the character at the start, in the middle, past 16 bytes,
    // absent (null), the terminator itself (`ch` 0), a character above 0x7f, `ch` with high bits.
    typed_test!(
        strchr_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_strchr,
        192,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x0041_6404);
            let s = DATA + 0x1000 + seed % 16;
            let len = [0u32, 1, 5, 15, 16, 17, 40][(seed / 16 % 7) as usize];
            for i in 0..48 {
                c.bus.write8(s + i, 0x41 + (r.next_u32() % 20) as u8);
            }
            c.bus.write8(s + len, 0);
            let ch: u32 = match seed % 5 {
                0 => 0,
                1 => 0x142,
                2 => 0x7a,
                3 => 0x90,
                _ => 0x41 + r.next_u32() % 20,
            };
            if ch == 0x90 && len > 2 {
                c.bus.write8(s + len / 2, 0x90);
            }
            c.g[A0][0] = s as u64;
            c.g[A1][0] = ch as u64;
        }
    );

    // StreamFile_OnClose: the open queued with and without a request.
    typed_test!(
        on_close_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_on_close,
        8,
        false,
        |c: &mut Cpu, seed: u32| {
            base(c, seed, 0x003e_0118);
            stream(c);
            script(
                c,
                EA_FILE_QUEUE_OPEN,
                &[[0, 0x0090_1000][(seed % 2) as usize]],
            );
            c.g[A2][0] = ST as u64;
        }
    );

    // StreamFile_IssueRead (seed decoded as wrapped x room x source x skip x requests, then a
    // second round with an unaligned pending size): the write cursor before the read cursor
    // (room up to it) or after (room to the end); plenty of room, too little (move the pending
    // data: memory-backed or file-backed, aligned or not, a wrap marker at the read cursor or
    // not) or no room (state 2); a memory source (copy, past or inside the source's end) or a
    // file (queue the read; no request returned or one with the callback); a normal word, a
    // wrap marker (-1), a skip marker (-2) or no data at the read cursor; no request, a taken
    // one (state 1) or one the ring has left (freed, then kept).
    typed_test!(
        issue_read_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_issue_read,
        288,
        false,
        |c: &mut Cpu, seed: u32| {
            base(c, seed, 0x003e_03d0);
            stream(c);
            let mut k = seed % 144;
            let wrapped = k % 2 == 0;
            k /= 2;
            let room = k % 3; // 0 plenty, 1 little (move), 2 tiny (full)
            k /= 3;
            let memory = k % 2 == 0;
            k /= 2;
            let skip = k % 4;
            k /= 4;
            let reqv = k % 3;
            let end = RB + 0x3000;
            put(c, ST + SF_RING_START, RB);
            put(c, ST + SF_RING_CUR, RB);
            put(c, ST + SF_RING_END, end);
            put(c, ST + SF_MIN_READ, 0x800);
            put(c, ST + SF_SOURCE, SRC);
            put(c, ST + SF_OFFSET, 0x40);
            put(c, ST + SF_FILE, 0x77);
            put(c, ST + SF_STATE, 0);
            let used = if seed / 144 == 0 { 0x80 } else { 0x83 };
            let (rd, wr) = if wrapped {
                let rd = RB + 0x2000;
                (rd, if room == 0 { RB + 0x100 } else { rd - 0x100 })
            } else {
                let wr = if room == 0 { RB + 0x2000 } else { end - 0x400 };
                let rd = if skip == 3 && room == 1 {
                    RB + 0x2900
                } else if room == 2 {
                    RB + 0x40
                } else {
                    RB + 0x1000
                };
                (rd, wr)
            };
            put(c, ST + SF_RD, rd);
            put(c, ST + SF_WR, wr);
            let pend = if skip == 3 { rd } else { wr - used };
            put(c, ST + SF_PEND, pend);
            // The words at the read cursor, and where a wrap leads.
            match skip {
                1 => put(c, rd, 0xffff_ffff),
                2 => {
                    put(c, rd, 0xffff_fffe);
                    put(c, rd + 4, 0x40);
                    put(c, rd + 0x40, 0x2222);
                }
                _ => put(c, rd, 0x1234),
            }
            put(c, RB, 0x1111);
            // The memory source or the file.
            put(c, SRC + RQ_KIND, if memory { 1 } else { 2 });
            put(c, SRC + RQ_SRC, 0x0070_0000);
            put(
                c,
                SRC + RQ_LEN,
                if seed % 3 == 0 { 0x60 } else { 0x10_0000 },
            );
            // The request list.
            let (node, req) = (DATA + 0x9000, DATA + 0x9100);
            put(c, ST + SF_REQ_HEAD, node);
            put(c, node + RQ_NEXT, if reqv == 0 { 0 } else { req });
            put(c, req + RQ_STATE, if reqv == 1 { 1 } else { 0 });
            put(c, req + RQ_END, RB + 0x500);
            script(c, STREAM_RING_IN_RANGE, &[0, 1]);
            script(
                c,
                EA_FILE_QUEUE_READ,
                &[[0, 0x0090_2000][(seed / 7 % 2) as usize]],
            );
            c.g[A0][0] = ST as u64;
            c.g[A1][0] = (seed % 5) as u64;
        }
    );

    // StreamFile_LookupRequest: the index past the count, a mismatching id, a free record, a
    // hit, index bits above the low byte.
    typed_test!(
        lookup_request_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_lookup_request,
        78,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003d_fdd0);
            stream(c);
            put(c, ST + SF_NREQ, 4);
            put(c, ST + SF_REQS, REQS);
            let generation = 1 + seed % 5;
            for i in 0..4u32 {
                put(c, REQS + RQ_SIZE * i + RQ_ID, i | generation << 8);
                put(c, REQS + RQ_SIZE * i + RQ_STATE, r.next_u32() % 2);
            }
            let idx = [0u32, 1, 3, 4, 0xff, 2][(seed % 6) as usize];
            let id = if seed / 6 % 2 == 0 {
                idx | generation << 8
            } else {
                idx | (generation + 1) << 8
            };
            c.g[A0][0] = ST as u64;
            c.g[A1][0] = id as u64;
            if seed % 13 == 0 {
                c.g[A1][0] = (id | 0x1_0000) as u64;
            }
        }
    );

    // StreamFile_CalcMemSize: small and large counts (the multiplications wrap).
    typed_test!(
        calc_mem_size_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_calc_mem_size,
        24,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003e_06b0);
            c.g[A0][0] = (r.next_u32() % 300) as u64;
            c.g[A1][0] = (r.next_u32() % 20) as u64;
            c.g[A2][0] = if seed % 4 == 0 {
                r.next_u32() as u64
            } else {
                (r.next_u32() % 20) as u64
            };
            if seed % 5 == 0 {
                c.g[A0][0] = r.next_u32() as u64;
            }
        }
    );

    const ROOMS: [u32; 10] = [
        0x17ff, 0x1800, 0x3fff, 0x4000, 0x7fff, 0x8000, 0xffff, 0x1_0000, 0x1_ffff, 0x2_0000,
    ];
    const SHAPES: [(u32, u32, u32); 9] = [
        (2, 1, 1),
        (5, 3, 2),
        (256, 16, 16),
        (3, 4, 5),
        (1, 1, 1),
        (257, 1, 1),
        (4, 0, 0),
        (4, 17, 1),
        (4, 2, 0),
    ];

    // StreamFile_Create: each failed check (too little room, fewer than 2 or more than 256
    // requests, no or too many sub-channels, no buffers or more than sub-channels), and success
    // with each of the five smallest-read classes (room just under and over each boundary).
    typed_test!(
        create_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_create,
        90,
        true,
        |c: &mut Cpu, seed: u32| {
            base(c, seed, 0x003e_06d8);
            let (n, subs, bufs) = SHAPES[(seed / 10) as usize % 9];
            let room = ROOMS[(seed % 10) as usize];
            let needed = 0x400;
            script(c, STREAM_CALC_MEM_SIZE, &[needed]);
            pattern(c, ST, 0x5000);
            c.g[A0][0] = n as u64;
            c.g[A1][0] = subs as u64;
            c.g[A2][0] = bufs as u64;
            c.g[A3][0] = ST as u64;
            c.g[T0][0] = (needed + room) as u64;
        }
    );

    // StreamFile_SetChannelFilter: an invalid handle, a channel <= 0, past the table, equal to
    // the table size with a filter or parameter given (already set) or none, limits -3
    // (rejected), -2, -1, 0 and positive, past the buffer count, a started stream (state != 0),
    // and success.
    typed_test!(
        set_channel_filter_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_set_channel_filter,
        240,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003e_0948);
            stream(c);
            put(c, VALID, (seed % 11 == 0) as u32);
            put(c, ST + SF_NSUB, [2u32, 3, 4][(seed % 3) as usize]);
            put(c, ST + SF_NBUF, [2u32, 3][(seed / 3 % 2) as usize]);
            put(c, ST + SF_STATE, [0u32, 0, 0, 1][(seed / 6 % 4) as usize]);
            put(c, ST + SF_SUBS, DATA + 0x6000);
            pattern(c, DATA + 0x6000, 0x30);
            c.g[A0][0] = 7;
            c.g[A1][0] = sx([-1i32, 0, 1, 2, 3, 5][(r.next_u32() % 6) as usize] as u32);
            c.g[A2][0] = [0u64, 5][(seed / 24 % 2) as usize];
            c.g[A3][0] = [0u64, 7][(seed / 48 % 2) as usize];
            c.g[T0][0] = sx([-3i32, -2, -1, 0, 1, 2, 3, 5][(seed / 5 % 8) as usize] as u32);
        }
    );

    // StreamFile_Destroy: an invalid handle, a stream not reading (state 0 or 2: invalidated at
    // once) and a reading one (state 1: polled until `EAThread_Yield` clears the state; the
    // current-thread check true and false), with a file (closed) or without.
    typed_test!(
        destroy_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_destroy,
        48,
        true,
        |c: &mut Cpu, seed: u32| {
            base(c, seed, 0x003e_0a28);
            stream(c);
            put(c, VALID, (seed % 12 == 0) as u32);
            let state = [0u32, 1, 2, 1][(seed % 4) as usize];
            put(c, ST + SF_STATE, state);
            put(c, ST + SF_FILE, [0u32, 0x55][(seed / 4 % 2) as usize]);
            put(c, YIELD_CLEARS, ST + SF_STATE);
            script(
                c,
                EA_THREAD_IS_CURRENT,
                &[[0u32, 1][(seed / 8 % 2) as usize]],
            );
            c.g[A0][0] = 9;
        }
    );

    // StreamFile_SetPriority: valid and invalid handles.
    typed_test!(
        set_priority_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_set_priority,
        8,
        true,
        |c: &mut Cpu, seed: u32| {
            base(c, seed, 0x003e_0ad8);
            stream(c);
            put(c, VALID, (seed % 4 == 0) as u32);
            c.g[A0][0] = 3;
            c.g[A1][0] = (100 + seed) as u64;
            c.g[A2][0] = (200 + seed) as u64;
        }
    );

    // StreamFile_SetLowWater: an invalid handle; the buffered bytes on the same side of the old
    // and new level (below both, above both) or between them (starved re-armed, both ways).
    typed_test!(
        set_low_water_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_set_low_water,
        40,
        true,
        |c: &mut Cpu, seed: u32| {
            base(c, seed, 0x003e_0b28);
            stream(c);
            put(c, VALID, (seed % 13 == 0) as u32);
            put(c, ST + SF_BUFFERED, 5);
            put(c, ST + SF_LOW_WATER, [2u32, 5, 9][(seed % 3) as usize]);
            script(c, STREAM_SET_STARVED, &[0x31]);
            c.g[A0][0] = 3;
            c.g[A1][0] = [3u64, 6, 10, 1][(seed / 3 % 4) as usize];
        }
    );

    // StreamFile_SetStarved: an invalid handle, starved cleared, set while reading (the request
    // priority re-armed) and while not reading (any other state).
    typed_test!(
        set_starved_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_set_starved,
        36,
        true,
        |c: &mut Cpu, seed: u32| {
            base(c, seed, 0x003e_0b98);
            stream(c);
            put(c, VALID, (seed % 9 == 0) as u32);
            put(c, ST + SF_STATE, [1u32, 0, 3][(seed / 2 % 3) as usize]);
            c.g[A0][0] = 3;
            c.g[A1][0] = [0u64, 1][(seed % 2) as usize];
        }
    );

    // StreamFile_GetChannel: an invalid handle, an index <= 0, past the buffer count, the last
    // valid one.
    typed_test!(
        get_channel_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_get_channel,
        28,
        true,
        |c: &mut Cpu, seed: u32| {
            base(c, seed, 0x003e_0bf8);
            stream(c);
            put(c, VALID, (seed % 7 == 0) as u32);
            put(c, ST + SF_NBUF, 3);
            put(c, ST + SF_BUFS, BUFS);
            c.g[A0][0] = 3;
            c.g[A1][0] = sx([-1i32, 0, 1, 2, 3, 4, 100][(seed % 7) as usize] as u32);
        }
    );

    // StreamFile_GetChannelId: valid and invalid handles.
    typed_test!(
        get_channel_id_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_get_channel_id,
        6,
        true,
        |c: &mut Cpu, seed: u32| {
            base(c, seed, 0x003e_0c58);
            stream(c);
            put(c, VALID, (seed % 3 == 0) as u32);
            put(c, CH + 4, 40 + seed);
            c.g[A0][0] = 3;
        }
    );

    // StreamFile_QueueFile: an invalid handle, no request allocated, an explicit length, a
    // length summed over chunks (the terminator first, or after one or two chunks), the queue
    // idle (state set and started) or busy.
    typed_test!(
        queue_file_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_queue_file,
        72,
        true,
        |c: &mut Cpu, seed: u32| {
            base(c, seed, 0x003e_0d80);
            stream(c);
            pattern(c, REQS, 0x60);
            put(c, VALID, (seed % 17 == 0) as u32);
            put(c, ST + SF_STATE, [0u32, 3][(seed % 2) as usize]);
            script(
                c,
                STREAM_ALLOC_REQUEST,
                &[if seed % 9 == 1 { 0 } else { REQS }],
            );
            // Chunks: tag 1 (0x20), tag 2 (0x30), then the terminator tag 9 (0x10).
            let data = DATA + 0xa000;
            put(c, data, 1);
            put(c, data + 4, 0x20);
            put(c, data + 0x20, 2);
            put(c, data + 0x24, 0x30);
            put(c, data + 0x50, 9);
            put(c, data + 0x54, 0x10);
            let term = [1u32, 2, 9][(seed / 2 % 3) as usize];
            c.g[A0][0] = 3;
            c.g[A1][0] = data as u64;
            c.g[A2][0] = [0u64, 0x123][(seed / 6 % 2) as usize];
            c.g[A3][0] = term as u64;
        }
    );

    // StreamFile_GetReadState, GetBufferSize, GetBufferedBytes: valid and invalid handles.
    typed_test!(
        get_read_state_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_get_read_state,
        6,
        true,
        |c: &mut Cpu, seed: u32| {
            base(c, seed, 0x003e_14f8);
            stream(c);
            put(c, VALID, (seed % 3 == 0) as u32);
            c.g[A0][0] = 3;
        }
    );

    typed_test!(
        get_buffer_size_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_get_buffer_size,
        6,
        true,
        |c: &mut Cpu, seed: u32| {
            base(c, seed, 0x003e_1580);
            stream(c);
            put(c, VALID, (seed % 3 == 0) as u32);
            put(c, ST + SF_RING_START, 0x1000 + seed);
            put(c, ST + SF_RING_END, 0x9000);
            c.g[A0][0] = 3;
        }
    );

    typed_test!(
        get_buffered_bytes_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_get_buffered_bytes,
        6,
        true,
        |c: &mut Cpu, seed: u32| {
            base(c, seed, 0x003e_15b8);
            stream(c);
            put(c, VALID, (seed % 3 == 0) as u32);
            c.g[A0][0] = 3;
        }
    );

    // StreamFile_GetRequestStatus: an invalid handle, no request found, a request found.
    typed_test!(
        get_request_status_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_get_request_status,
        9,
        true,
        |c: &mut Cpu, seed: u32| {
            base(c, seed, 0x003e_16b0);
            stream(c);
            pattern(c, REQS, 8);
            put(c, VALID, (seed % 3 == 0) as u32);
            script(c, STREAM_LOOKUP_REQUEST, &[[0, REQS][(seed % 2) as usize]]);
            c.g[A0][0] = 3;
            c.g[A1][0] = (0x105 + seed) as u64;
        }
    );

    // StreamFile_GetChunkRequest: an invalid handle, an idle channel (`+8` zero), a walk that
    // ends at the end of the list, at a taken request (state 1) and at one the ring covers
    // (after 0 to 2 requests the ring has not reached).
    typed_test!(
        get_chunk_request_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_get_chunk_request,
        120,
        true,
        |c: &mut Cpu, seed: u32| {
            base(c, seed, 0x003e_15e8);
            stream(c);
            put(c, VALID, (seed % 17 == 0) as u32);
            put(c, CH + 8, (seed % 9 != 1) as u32);
            put(c, CH + 0xc, 0x4000);
            put(c, ST + SF_RD, 0x2000);
            // Four requests R0 -> R1 -> R2 -> R3; the walk checks R1.. against the ring.
            for i in 0..4u32 {
                let r = REQS + RQ_SIZE * i;
                put(c, r + RQ_ID, 0x10 + i);
                put(c, r + RQ_NEXT, if i < 3 { r + RQ_SIZE } else { 0 });
                put(c, r + RQ_STATE, ((seed / 5 % 4) == i) as u32);
                put(c, r + RQ_END, 0x3000 + 0x100 * i);
            }
            put(c, ST + SF_REQ_HEAD, REQS);
            let k = (seed / 20 % 3) as usize;
            script(
                c,
                STREAM_RING_IN_RANGE,
                &[[0, 0, 1][k], [0, 1, 1][k], [1, 1, 0][k]],
            );
            c.g[A0][0] = 3;
        }
    );

    /// The ring slots the consume walk covers: four of 0x20 bytes at [`RB`].
    fn ring_slots(c: &mut Cpu, id: u32, wrap_at: Option<u32>) {
        for i in 0..4u32 {
            let tag = if wrap_at == Some(i) {
                0xffff_ffff
            } else {
                0x1000 + i
            };
            put(c, RB + 0x20 * i, tag);
            put(c, RB + 0x20 * i + 4, id << 24 | 0x20);
        }
    }

    // StreamFile_CancelRequest (seed decoded): an invalid handle; no request, an inactive one
    // (state 4), a taken one (state 1, freed) or an active one (tied to the current request or
    // not; followed by no request, an untaken one, or a taken one); entries with nothing pending
    // (skipped), the first range check failing (the drain walk, itself ended by the range check
    // or by the pending count) or holding (a synced range, or the slot walk: slots of this
    // channel consumed or not, a wrap marker or none); one or two entries.
    typed_test!(
        cancel_request_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_cancel_request,
        480,
        false,
        |c: &mut Cpu, seed: u32| {
            base(c, seed, 0x003e_0e90);
            stream(c);
            let mut k = seed;
            let look = k % 5; // 0 missing, 1 state 4, 2 state 1, 3 active tied, 4 active
            k /= 5;
            let chain = k % 3;
            k /= 3;
            let rir = k % 4;
            k /= 4;
            let synced = k % 2 == 1;
            k /= 2;
            let wrap = k % 2 == 1;
            k /= 2;
            let mine = k % 2 == 0;
            put(c, VALID, (seed % 41 == 40) as u32);
            let (node, req, next) = (REQS, REQS + RQ_SIZE, REQS + 2 * RQ_SIZE);
            put(c, ST + SF_REQ_HEAD, if look == 3 { req } else { node });
            put(c, req + RQ_STATE, [0u32, 4, 1, 0, 0][look as usize]);
            put(c, req + RQ_END, RB);
            put(c, req + RQ_NEXT, if chain == 0 { 0 } else { next });
            put(c, next + RQ_STATE, if chain == 2 { 1 } else { 0 });
            put(c, next + RQ_END, RB + 0x80);
            put(c, ST + SF_RD, RB);
            put(c, ST + SF_PEND, RB + 0x80);
            put(c, ST + SF_RING_CUR, RB + 0x40);
            if synced {
                // The range is empty: both ends the same.
                put(c, ST + SF_RD, RB + 0x80);
                put(c, req + RQ_END, RB + 0x80);
            }
            script(c, STREAM_LOOKUP_REQUEST, &[if look == 0 { 0 } else { req }]);
            put(c, ST + SF_NBUF, 1 + seed % 2);
            put(c, ST + SF_BUFS, BUFS);
            for e in 0..2u32 {
                let at = BUFS + 0x10 * e;
                put(c, at + 4, 5);
                put(c, at + 8, [0u32, 0x100, 0x100][((seed + e) % 3) as usize]);
                put(c, at + 0xc, 0x4000 + e);
            }
            ring_slots(
                c,
                if mine { 5 } else { 6 },
                if wrap { Some(1) } else { None },
            );
            // The range checks: the first (head, from) and the next ones.
            let s: [&[u32]; 4] = [&[0, 1, 1], &[1, 1, 0], &[1, 0, 1], &[0, 0, 1]];
            script(c, STREAM_RING_IN_RANGE, s[rir as usize]);
            c.g[A0][0] = 3;
            c.g[A1][0] = 0x105;
        }
    );

    // StreamFile_CancelAll (seed decoded): an invalid handle, no request listed, a listed one
    // not in state 1 or 2, one cancelled (the fake finishes it); the queued requests freed (none,
    // or two); no, one or two buffer entries; a ring with nothing between the cursors, or slots
    // turned into skip markers (a wrap marker or none); state 2 (the pending cursor at the wrap
    // target, or moved back with padding, and the aligned case without) or another state.
    typed_test!(
        cancel_all_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_cancel_all,
        432,
        false,
        |c: &mut Cpu, seed: u32| {
            base(c, seed, 0x003e_1110);
            stream(c);
            let mut k = seed;
            let listed = k % 4; // 0 none, 1 state 3, 2 state 1, 3 state 2
            k /= 4;
            let pend_far = k % 2 == 1;
            k /= 2;
            let wrap = k % 2 == 1;
            k /= 2;
            let empty_ring = k % 2 == 1;
            k /= 2;
            let state = [0u32, 2, 2][(k % 3) as usize];
            k /= 3;
            let nbuf = k % 3;
            put(c, VALID, (seed % 37 == 36) as u32);
            put(c, FLAGS, F_CANCEL_DONE | F_FREE_ADVANCES);
            let (cur, n0, n1, n2) = (REQS, REQS + RQ_SIZE, REQS + 2 * RQ_SIZE, REQS + 3 * RQ_SIZE);
            put(c, ST + SF_REQ_CANCEL, if listed == 0 { 0 } else { cur });
            put(c, cur + RQ_STATE, [0u32, 3, 1, 2][listed as usize]);
            put(c, cur + RQ_ID, 0x105);
            // Two queued requests to free: n0 -> n1 -> n2 (the tail).
            put(c, ST + SF_REQ_HEAD, if seed % 5 == 0 { n2 } else { n0 });
            put(c, n0 + RQ_NEXT, n1);
            put(c, n1 + RQ_NEXT, n2);
            put(c, ST + SF_REQ_TAIL, n2);
            put(c, ST + SF_NBUF, nbuf);
            put(c, ST + SF_BUFS, BUFS);
            pattern(c, BUFS, 12);
            put(c, ST + SF_BUFFERED, 0x300);
            // The ring from the read cursor to the pending cursor.
            let pend = if pend_far { RB + 0x80 } else { RB + 0x60 };
            for i in 0..4u32 {
                let tag = if wrap && i == 1 {
                    0xffff_ffff
                } else {
                    0x1000 + i
                };
                put(c, RB + 0x20 * i, tag);
                put(c, RB + 0x20 * i + 4, 0x7700_0020);
            }
            put(c, ST + SF_RD, if empty_ring { pend } else { RB });
            put(c, ST + SF_PEND, pend);
            put(c, ST + SF_RING_CUR, RB + 0x60);
            put(c, ST + SF_RING_START, RB + 0x400);
            put(c, ST + SF_STATE, state);
            c.g[A0][0] = 3;
        }
    );

    // =========================================================================================
    // The second half of the EA timer and the debug channels
    // (`target/gate/native/n3/list-n3-w2-ealib.txt`).
    //
    // Their callees are the gated fakes above (`EATimer_GetTicks`, `EATimer_DeadlinePassed`,
    // `EAThread_Destroy`, `vsprintf`, `printf`, the debug functions themselves); a fixture
    // scripts the results of a callee that a loop waits on. A function that returns a value is
    // compared through `RESULT`.
    // =========================================================================================

    /// Bytes `Debug_VPrintf`'s fake copies (from `a2 - 0x10`) to [`SPILL`]: the spilled variadic
    /// registers of `Debug_Printf` and `Debug_PrintfChannel2` are only visible through it.
    const SPILL_LEN: u32 = GATE + 0x1c;
    const SPILL: u32 = GATE + 0x2000;

    /// A pointer-like value (small, positive, so a register holds it the same either way).
    fn ptr_like(r: &mut Rng) -> u32 {
        (r.next_u32() & 0x00ff_fff0) | 0x0010_0000
    }

    /// Random contents for the device and channel tables and the initialised flag, and a
    /// callable (fake) output function or none in each device.
    fn debug_tables(c: &mut Cpu, r: &mut Rng, init: u32) {
        put(c, DEBUG_INIT_FLAG, init);
        for i in 0..DEBUG_DEVICES * 3 {
            put(c, DEBUG_DEVICE_TABLE + 4 * i, r.next_u32());
        }
        for d in 0..DEBUG_DEVICES {
            let f = if r.next_u32() % 3 == 0 {
                0
            } else {
                fakes::FAKE + 0x20 * (d + 1)
            };
            put(c, DEBUG_DEVICE_TABLE + DEBUG_DEVICE_SIZE * d + DEV_FUNC, f);
        }
        for i in 0..DEBUG_CHANNELS * 2 {
            put(c, DEBUG_CHANNEL_TABLE + 4 * i, r.next_u32());
        }
    }

    fn set_a(c: &mut Cpu, i: usize, v: u32) {
        c.g[[A0, A1, A2, A3][i]][0] = sx(v);
    }

    thread_local! {
        /// The seed being set up, and the `tick_timer` calls made, by seed.
        static TICK_SEED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
        static TICK_CALLS: std::cell::RefCell<Vec<(u32, Option<ssx3_ee_rt::TickTimer>)>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }

    /// The test's `tick_timer` hook: logs the request under the seed being run.
    fn rec_tick_timer(_: &mut Cpu, t: Option<ssx3_ee_rt::TickTimer>) {
        let seed = TICK_SEED.with(|s| s.get());
        TICK_CALLS.with(|l| l.borrow_mut().push((seed, t)));
    }

    /// Nonzero: the old `EATimer_Shutdown`'s guarded `DisableIntc(10)` (0x424880) and its
    /// `RemoveIntcHandler(10, id)` (0x423aa0) answer 0 and record nothing (their ports would record
    /// the `irq_enable`/`remove_handler` hook calls): the typed side stops the machine's tick
    /// (`Hooks::tick_timer(None)`) instead.
    const TIMER_KERNEL_OFF: u32 = GATE + 0x20;

    /// The two instances must differ in code: `fakes::hook` hooks each fake function once by
    /// its address, and identical instances can be merged into one function (one address), so
    /// the second slot would never be hooked. Their answers differ (the old body uses neither):
    /// the guarded `DisableIntc` reports a change (1), `RemoveIntcHandler` no handler left (0).
    fn timer_kernel_fake<const A: u32>(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC || c.bus.read32(TIMER_KERNEL_OFF) == 0 {
            return fakes::fall_back(c);
        }
        let ra = c.g[RA][0] as u32;
        c.g[V0][0] = u64::from(A == 0x0042_4880);
        c.pc = ra;
    }

    fn hook_timer_kernel() {
        fakes::hook(0x0042_4880, timer_kernel_fake::<0x0042_4880>);
        fakes::hook(0x0042_3aa0, timer_kernel_fake::<0x0042_3aa0>);
        assert_ne!(
            timer_kernel_fake::<0x0042_4880> as fn(&mut Cpu) as usize,
            timer_kernel_fake::<0x0042_3aa0> as fn(&mut Cpu) as usize,
            "the two timer kernel fakes were merged into one function"
        );
    }

    // EATimer_Shutdown: the tick installed (stopped, mark cleared) or not (nothing). Not compared
    // any more: the old body's `T1_MODE = 0` (a register outside RAM), `DisableIntc(10)` and
    // `RemoveIntcHandler` (the kernel handler is gone: [`TIMER_KERNEL_OFF`]); the typed side's
    // `tick_timer(None)` is checked after the run, once per seed with the mark set.
    #[test]
    fn timer_shutdown_matches() {
        const SEEDS: u32 = 12;
        let installed = |seed: u32| seed % 3 != 0;
        TICK_CALLS.with(|l| l.borrow_mut().clear());
        fakes::boundary_mapped(
            adapt_timer_shutdown,
            SEEDS,
            &|c, seed| {
                let mut r = base(c, seed, 0x003e_4d68);
                hook_timer_kernel();
                c.bus.write32(TIMER_KERNEL_OFF, 1);
                TICK_SEED.with(|s| s.set(seed));
                c.hooks.tick_timer = rec_tick_timer;
                put(
                    c,
                    TIMER_HANDLER_ID,
                    if installed(seed) { r.next_u32() | 1 } else { 0 },
                );
            },
            fakes::kernel_map,
            &[],
        );
        let want: Vec<_> = (0..crate::difftest::seed_count(SEEDS))
            .filter(|&s| installed(s))
            .map(|s| (s, None))
            .collect();
        assert_eq!(TICK_CALLS.with(|l| l.take()), want);
    }

    // EATimer_GetDelta: the tick count before and after, a counter that wrapped.
    typed_test!(
        timer_get_delta_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_timer_get_delta,
        24,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003e_4ea8);
            put(c, TIMER_DELTA_AT, r.next_u32());
            let now = if seed % 4 == 0 { 3 } else { r.next_u32() >> 1 };
            script(c, EA_TIMER_GET_TICKS, &[now]);
            put(c, TIMER_DEADLINE, r.next_u32());
        }
    );

    // EATimer_SetDeadline: a small and a wrapping delay.
    typed_test!(
        timer_set_deadline_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_timer_set_deadline,
        24,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003e_4f08);
            let now = if seed % 3 == 0 {
                0xffff_fff0
            } else {
                r.next_u32()
            };
            script(c, EA_TIMER_GET_TICKS, &[now]);
            put(c, TIMER_DEADLINE, r.next_u32());
            set_a(c, 0, [0, 7, r.next_u32(), 0xffff_ffff][(seed % 4) as usize]);
        }
    );

    // EATimer_DeadlinePassed: now before, at and after the deadline, across the wrap.
    typed_test!(
        timer_deadline_passed_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_timer_deadline_passed,
        40,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003e_4f80);
            let deadline = if seed % 2 == 0 {
                r.next_u32()
            } else {
                0x7fff_fff0
            };
            let now = deadline.wrapping_add(
                [0, 1, 0xffff_ffff, 0x7fff_ffff, 0x8000_0000][(seed / 2 % 5) as usize],
            );
            script(c, EA_TIMER_GET_TICKS, &[now]);
            put(c, TIMER_DEADLINE, deadline);
        }
    );

    // EATimer_WaitDeadline: due at once, or after one to four rounds of callbacks and yields.
    typed_test!(
        timer_wait_deadline_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_timer_wait_deadline,
        20,
        false,
        |c: &mut Cpu, seed: u32| {
            base(c, seed, 0x003e_4f40);
            let rounds = (seed % 5) as usize;
            let mut v = vec![0; rounds];
            v.push(1 + seed % 3);
            script(c, EA_TIMER_DEADLINE_PASSED, &v);
        }
    );

    // EATimer_Delay: no wait (a zero or already past end), and one to three rounds; the end tick
    // wraps for some seeds.
    typed_test!(
        timer_delay_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_timer_delay,
        32,
        false,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003e_4fb0);
            let start = if seed % 5 == 4 {
                0xffff_fff0
            } else {
                0x1000 + (r.next_u32() & 0xfff)
            };
            let dt = [0, 5, 40, 0xffff_ff00][(seed % 4) as usize];
            let end = start.wrapping_add(dt);
            let rounds = (seed / 4 % 4) as usize;
            let mut v = vec![start];
            v.extend(vec![end.wrapping_sub(3); rounds]);
            v.push(end.wrapping_add(2));
            script(c, EA_TIMER_GET_TICKS, &v);
            set_a(c, 0, dt);
        }
    );

    // EATimer_GetTickRate.
    typed_test!(
        timer_get_tick_rate_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_timer_get_tick_rate,
        6,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003e_5008);
            put(c, TIMER_TICK_RATE, r.next_u32());
        }
    );

    // EAThread_DestroyThunk: the thread goes through to EAThread_Destroy, its result comes back.
    typed_test!(
        thread_destroy_thunk_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_thread_destroy_thunk,
        8,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003e_5268);
            let t = ptr_like(&mut r);
            set_a(c, 0, t);
            script(c, EA_THREAD_DESTROY, &[r.next_u32() >> 1]);
        }
    );

    // EATimer_ClearCallbacks: the sixteen records (filled with a pattern) go through EA_MemSet.
    typed_test!(
        timer_clear_callbacks_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_timer_clear_callbacks,
        4,
        false,
        |c: &mut Cpu, seed: u32| {
            base(c, seed, 0x003e_57d0);
            pattern(c, TIMER_TABLE, 0x40);
        }
    );

    // EATimer_RemoveCallback: the function at each of the sixteen records, absent, present
    // twice (the first goes), null (matches the first free record or none).
    typed_test!(
        timer_remove_callback_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_timer_remove_callback,
        96,
        false,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003e_58c8);
            let function = 0x0030_0000 + 0x10 * (seed % 17);
            for i in 0..TIMER_COUNT {
                let e = TIMER_TABLE + 0x10 * i;
                // Slot i holds the function for seed % 17 == i; 16 is absent.
                let held = if i == seed % 17
                    || (seed % 17 < 16 && seed % 5 == 0 && i > seed % 17 && i % 3 == 0)
                {
                    function
                } else if (seed / 17) % 3 == 0 && i % 4 == 1 {
                    0
                } else {
                    0x0040_0000 + i
                };
                put(c, e, held);
                put(c, e + 4, r.next_u32());
                put(c, e + 8, r.next_u32());
                put(c, e + 0xc, r.next_u32());
            }
            let function = if seed % 11 == 10 { 0 } else { function };
            set_a(c, 0, function);
        }
    );

    // EATimer_ServiceFor: time already up (no pass), one empty pass then time up, a pass that
    // returns nonzero, two passes then time up; ticks 0, small and a wrapped end.
    typed_test!(
        timer_service_for_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_timer_service_for,
        64,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003e_5a10);
            let ticks = [0, 3, 100, 0xffff_ff00][(seed % 4) as usize];
            let start = 0x1000 + (r.next_u32() & 0xfff);
            let end = start.wrapping_add(ticks);
            let (before, after) = (end.wrapping_sub(5), end.wrapping_add(1));
            let (ticks_seq, pass_seq): (Vec<u32>, Vec<u32>) = match seed / 4 % 4 {
                0 => (vec![start, after], vec![0]),
                1 => (vec![start, before, after], vec![0]),
                2 => (vec![start, before, before, before], vec![0, 7]),
                _ => (vec![start, before, before, after], vec![0, 0]),
            };
            script(c, EA_TIMER_GET_TICKS, &ticks_seq);
            script(c, EA_TIMER_SERVICE_CALLBACKS, &pass_seq);
            set_a(c, 0, ticks);
        }
    );

    // EATimer_SetVideoMode: every mode from -2 to 5 (1, 2, 3 store; the rest leave it).
    typed_test!(
        timer_set_video_mode_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_timer_set_video_mode,
        16,
        false,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003e_6690);
            put(c, TIMER_HBLANK_RATE, r.next_u32());
            set_a(c, 0, (seed % 8).wrapping_sub(2));
        }
    );

    // Debug_SetChannelFlag: device 0 to 9 (past the table too), enable values with bit 0 set
    // and clear.
    typed_test!(
        debug_set_channel_flag_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_debug_set_channel_flag,
        40,
        false,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003e_5a78);
            debug_tables(c, &mut r, 1);
            set_a(c, 0, seed % 10);
            set_a(c, 1, [0, 1, 2, 3, 0xffff_ffff][(seed / 10 % 5) as usize]);
        }
    );

    // Debug_SetChannelState: channel 0 (all), 1 (the real ones), a single one (also past the
    // table), enable zero and nonzero.
    typed_test!(
        debug_set_channel_state_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_debug_set_channel_state,
        72,
        false,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003e_5aa8);
            debug_tables(c, &mut r, 1);
            set_a(c, 0, [0, 1, 2, 5, 13, 14, 63, 64, 70][(seed % 9) as usize]);
            set_a(c, 1, [0, 1, 5, 0xffff_ffff][(seed / 9 % 4) as usize]);
        }
    );

    // Debug_InitChannels: before (tables set up, then EnableChannel/EnableOutput) and after (the
    // flag set: nothing).
    typed_test!(
        debug_init_channels_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_debug_init_channels,
        16,
        false,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003e_5b60);
            let init = if seed % 4 == 3 { r.next_u32() | 1 } else { 0 };
            debug_tables(c, &mut r, init);
        }
    );

    // Debug_VPrintf: tables not set up (InitChannels fake), channel disabled (nothing more),
    // enabled with random devices (enabled or not, with or without a function), channels
    // past 63.
    typed_test!(
        debug_v_printf_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_debug_v_printf,
        96,
        false,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003e_5c78);
            let channel = seed % 70;
            debug_tables(c, &mut r, (seed / 70 % 2) as u32);
            // The channel is enabled for most seeds, every device for some.
            let e = channel_entry(channel) + CH_FLAGS;
            let flags = r.next_u32();
            put(c, e, if seed % 5 == 4 { flags & !1 } else { flags | 1 });
            if seed % 3 == 0 {
                for d in 0..DEBUG_DEVICES {
                    let e = device_entry(d);
                    put(c, e + DEV_ENABLED, 1);
                    put(c, e + DEV_FUNC, fakes::FAKE + 0x20 * (d + 1));
                }
            }
            set_a(c, 0, channel);
            let (fmt, ap) = (ptr_like(&mut r), ptr_like(&mut r));
            set_a(c, 1, fmt);
            set_a(c, 2, ap);
        }
    );

    // Debug_Printf: the variadic registers a2..t3 and f12..f18 end up in the frame the fake
    // VPrintf copies (the spill area is compared).
    typed_test!(
        debug_printf_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_debug_printf,
        12,
        false,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003e_5d30);
            put(c, SPILL_LEN, 0x40);
            for w in 0..0x20 {
                put(c, SPILL + 4 * w, 0x5a5a_0000 + w);
            }
            let (channel, fmt) = (seed % 70, ptr_like(&mut r));
            set_a(c, 0, channel);
            set_a(c, 1, fmt);
            for reg in [A2, A3, T0, T1, T2, T3] {
                c.g[reg][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
            }
            for f in [12, 14, 16, 18] {
                c.f[f] = r.next_u32();
            }
        }
    );

    // Debug_PrintfChannel2: as above, from a1 on, on channel 2.
    typed_test!(
        debug_printf_channel2_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_debug_printf_channel2,
        12,
        false,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003e_5d78);
            put(c, SPILL_LEN, 0x38 + 0x10);
            for w in 0..0x20 {
                put(c, SPILL + 4 * w, 0x5a5a_0000 + w);
            }
            let fmt = ptr_like(&mut r);
            set_a(c, 0, fmt);
            for reg in [A1, A2, A3, T0, T1, T2, T3] {
                c.g[reg][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
            }
            for f in [12, 14, 16, 18] {
                c.f[f] = r.next_u32();
            }
        }
    );

    // Debug_EnableOutput: a device with a function (tables set up if needed, then the flag) and
    // one without (nothing).
    typed_test!(
        debug_enable_output_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_debug_enable_output,
        48,
        false,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003e_5dc8);
            debug_tables(c, &mut r, (seed % 2) as u32);
            let device = seed / 2 % 10;
            if seed % 5 == 0 {
                put(c, device_entry(device) + DEV_FUNC, 0);
            }
            set_a(c, 0, device);
            set_a(c, 1, [0, 1, 6][(seed / 20 % 3) as usize]);
        }
    );

    // Debug_IsOutputEnabled: tables set up or not; the enabled bit set and clear.
    typed_test!(
        debug_is_output_enabled_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_debug_is_output_enabled,
        40,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003e_5e38);
            debug_tables(c, &mut r, (seed % 2) as u32);
            set_a(c, 0, seed / 2 % 10);
        }
    );

    // Debug_SetOutput: name and function stored, tables set up or not.
    typed_test!(
        debug_set_output_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_debug_set_output,
        40,
        false,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003e_5e88);
            debug_tables(c, &mut r, (seed % 2) as u32);
            set_a(c, 0, seed / 2 % 10);
            let (name, output) = (ptr_like(&mut r), ptr_like(&mut r));
            set_a(c, 1, name);
            set_a(c, 2, output);
        }
    );

    // Debug_EnableChannel: tables set up or not, then SetChannelState (a fake).
    typed_test!(
        debug_enable_channel_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_debug_enable_channel,
        24,
        false,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003e_5ef8);
            debug_tables(c, &mut r, (seed % 2) as u32);
            set_a(c, 0, seed / 2 % 70);
            set_a(c, 1, [0, 1, 9][(seed / 4 % 3) as usize]);
        }
    );

    // Debug_IsChannelEnabled.
    typed_test!(
        debug_is_channel_enabled_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_debug_is_channel_enabled,
        40,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003e_5f48);
            debug_tables(c, &mut r, (seed % 2) as u32);
            set_a(c, 0, seed / 2 % 66);
        }
    );

    // Debug_SetChannelName.
    typed_test!(
        debug_set_channel_name_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_debug_set_channel_name,
        40,
        false,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003e_5f98);
            debug_tables(c, &mut r, (seed % 2) as u32);
            set_a(c, 0, seed / 2 % 66);
            let name = ptr_like(&mut r);
            set_a(c, 1, name);
        }
    );

    // Debug_OutputDirect: tables set up or not; a device with a function (called with a1, a2)
    // and without.
    typed_test!(
        debug_output_direct_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_debug_output_direct,
        48,
        false,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003e_5ff0);
            debug_tables(c, &mut r, (seed % 2) as u32);
            let device = seed / 2 % 8;
            if seed % 5 == 0 {
                put(c, device_entry(device) + DEV_FUNC, 0);
            }
            set_a(c, 0, device);
            let (a1, a2) = (ptr_like(&mut r), ptr_like(&mut r));
            set_a(c, 1, a1);
            set_a(c, 2, a2);
        }
    );

    // Debug_ConsoleOutput: printf(text).
    typed_test!(
        debug_console_output_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_debug_console_output,
        6,
        false,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003e_6428);
            let (channel, text) = (seed % 70, ptr_like(&mut r));
            set_a(c, 0, channel);
            set_a(c, 1, text);
        }
    );

    // =========================================================================================
    // The MIDI sequencer, EAC_Unpack and the path-event helpers
    // (`target/gate/native/n3/list-n3-w3-ealib2.txt`). The sequence and voice tables are random
    // with controlled fields; `SNDMIDI_GetSlot`, `SND_HandleToChannel`, `SND_Play`,
    // `SND_MidiToVolume`, `SNDMIDI_GetStatus` answer from scripts. The callees that take fewer
    // than four arguments are compared up to the last nonzero argument of the typed side.
    // =========================================================================================

    /// A channel word, then the song data the read position points into.
    const MIDI_STATE: u32 = DATA + 0x7000;
    const MIDI_SONG: u32 = DATA + 0x7100;
    const MIDI_LOOP_AT: u32 = DATA + 0x7180;

    /// The sequence table random, the note voices random but for their sequence, channel and key
    /// (each matches `slot`, `chan`, `key` in three of four), velocity (negative in one of four)
    /// and handle (negative in one of four); the read position at [`MIDI_SONG`] with random song
    /// data and a random channel word at [`MIDI_STATE`].
    fn midi_fixture(c: &mut Cpu, r: &mut Rng, slot: u32, chan: u32, key: u32) {
        fill(c, r, MIDI_SEQS, MIDI_SEQ_COUNT * MIDI_SEQ_SIZE / 4);
        for i in 0..MIDI_VOICE_COUNT {
            let k = r.next_u32();
            let v = voice_addr(i);
            let other = |same: bool, value: u32| if same { value } else { value + 1 };
            c.bus
                .write8(v + NV_SEQ, other(k & 3 != 0, slot) as u8 & 0x0f);
            c.bus
                .write8(v + NV_CHANNEL, other((k >> 2) & 3 != 0, chan) as u8);
            c.bus
                .write8(v + NV_KEY, other((k >> 4) & 3 != 0, key) as u8);
            c.bus.write8(
                v + NV_VELOCITY,
                if (k >> 6) & 3 == 0 {
                    0xff
                } else {
                    (k >> 8) as u8 & 0x7f
                },
            );
            let handle = if (k >> 16) & 3 == 0 {
                u32::MAX
            } else {
                0x1000 + i
            };
            c.bus.write32(v + NV_HANDLE, handle);
        }
        fill(c, r, MIDI_STATE, 1);
        fill(c, r, MIDI_SONG, 8);
        put(c, seq_addr(slot) + SQ_READ, MIDI_SONG);
        put(c, seq_addr(slot) + SQ_LOOP, MIDI_LOOP_AT);
    }

    const NEG: u32 = 0xffff_ffff;

    // EAC_Unpack: RefPack_Unpack with the four argument registers, its result.
    typed_test!(
        eac_unpack_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_eac_unpack,
        4,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003b_47f8);
            for i in 0..4 {
                let v = ptr_like(&mut r);
                set_a(c, i, v);
            }
        }
    );

    // SNDMIDI_UpdateFade: the fade up (not reached, reached, step 0 above and below the target)
    // and down (not reached, reached), the volume turning negative (SNDMIDI_Stop, result 1),
    // random fields; the note voices of the slot with live and dead handles, other slots' ones.
    typed_test!(
        midi_update_fade_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_midi_update_fade,
        128,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003b_8de8);
            let slot = seed % 16;
            midi_fixture(c, &mut r, slot, 0, 0);
            let seq = seq_addr(slot);
            let (vol, fade, target) = match (seed / 16) % 8 {
                0 => (0x1_0000u32, 0x1000u32, 0x10_0000u32),
                1 => (0x1_0000, 0x1000, 0x1_0000),
                2 => (0x10_0000, 0xffff_f000, 0x1_0000),
                3 => (0x1_0000, 0xffff_f000, 0x1_0000),
                4 => (0x1_0000, 0xfffe_0000, 0xfffe_0000),
                5 => (0x5000_0000, 0, 0x1000),
                6 => (0x4_0000, 0, 0x5_0000),
                _ => (r.next_u32(), r.next_u32() >> 12, r.next_u32()),
            };
            put(c, seq + SQ_VOL, vol);
            put(c, seq + SQ_FADE, fade);
            put(c, seq + SQ_TARGET, target);
            set_a(c, 0, slot);
        }
    );

    // SNDMIDI_NotesFinished: none sounding (every handle ends), the first live voice sounding,
    // sounding after two ended ones; voices of the slot and of others, live and dead handles.
    typed_test!(
        midi_notes_finished_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_midi_notes_finished,
        48,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003b_8ee8);
            let slot = seed % 16;
            midi_fixture(c, &mut r, slot, 0, 0);
            let answers: &[u32] = match (seed / 16) % 3 {
                0 => &[NEG],
                1 => &[3],
                _ => &[NEG, NEG, 7],
            };
            script(c, SND_HANDLE_TO_CHANNEL, answers);
            set_a(c, 0, slot);
        }
    );

    // SNDMIDI_NoteOn: the round robin counter (0, 10, 23, negative, large), a voice found at
    // the first try, the fourth, the thirteenth or never (the velocity byte is skipped), drum
    // bank on channel 9, channel 9 without a drum bank, another channel; the play handle
    // negative or not (the voice remembers sequence, channel and key only when it is not).
    typed_test!(
        midi_note_on_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_midi_note_on,
        120,
        false,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003b_8f78);
            let slot = seed % 16;
            let key = r.next_u32() % 128;
            midi_fixture(c, &mut r, slot, 0, key);
            let seq = seq_addr(slot);
            put(
                c,
                MIDI_VOICE_NEXT,
                [0, 10, 23, 0xffff_ffe0, 1000][(seed % 5) as usize],
            );
            let thirteen = [5u32, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, NEG];
            let answers: &[u32] = match (seed / 5) % 4 {
                0 => &[NEG],
                1 => &[5, 5, 5, NEG],
                2 => &[5],
                _ => &thirteen,
            };
            script(c, SND_HANDLE_TO_CHANNEL, answers);
            let channel_case = (seed / 20) % 3;
            let ch = [9, 9, 3][channel_case as usize];
            c.bus.write16(
                seq + SQ_DRUM_BANK,
                if channel_case == 1 { 0xffff } else { 5 },
            );
            let play = if (seed / 60) % 2 == 0 { 0x1234 } else { NEG };
            script(c, SND_PLAY, &[play]);
            set_a(c, 0, slot);
            set_a(c, 1, MIDI_STATE);
            set_a(c, 2, ch);
            set_a(c, 3, key);
        }
    );

    // SNDMIDI_NoteOff: a matching sounding voice (keyed off, velocity -1), a matching one with a
    // negative velocity skipped, none matching (all of another sequence).
    typed_test!(
        midi_note_off_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_midi_note_off,
        64,
        false,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003b_9140);
            let slot = seed % 16;
            midi_fixture(c, &mut r, slot, 1, 60);
            if (seed / 16) % 4 == 3 {
                for i in 0..MIDI_VOICE_COUNT {
                    c.bus
                        .write8(voice_addr(i) + NV_SEQ, ((slot + 3) & 15) as u8);
                }
            }
            set_a(c, 0, slot);
            set_a(c, 1, 1);
            set_a(c, 2, 60);
        }
    );

    // SNDMIDI_ControlChange: controllers 20, 30 (repeat count forever with value byte 0, 3 or
    // 0x7f, count 5, count 0, 0xff), 7, 10 (pan result positive and negative), another one.
    typed_test!(
        midi_control_change_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_midi_control_change,
        224,
        false,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003b_91e0);
            let slot = seed % 16;
            midi_fixture(c, &mut r, slot, 2, 0);
            let seq = seq_addr(slot);
            let controller = [20, 30, 30, 30, 7, 10, 3][(seed % 7) as usize];
            c.bus.write8(
                seq + SQ_REPEATS,
                [0x7f, 5, 0, 0xff][((seed / 7) % 4) as usize],
            );
            c.bus
                .write8(MIDI_SONG, [0, 3, 0x7f, 0x40][((seed / 28) % 4) as usize]);
            script(
                c,
                SND_MIDI_TO_VOLUME,
                &[[0x1234, 0xffff_fe00][((seed / 2) % 2) as usize]],
            );
            set_a(c, 0, slot);
            set_a(c, 1, MIDI_STATE);
            set_a(c, 2, 2);
            set_a(c, 3, controller);
        }
    );

    // SNDMIDI_PitchBend: the data byte small, large and negative (the value / 128 rounding
    // toward zero), random song bytes.
    typed_test!(
        midi_pitch_bend_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_midi_pitch_bend,
        64,
        false,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003b_93c8);
            let slot = seed % 16;
            midi_fixture(c, &mut r, slot, 2, 0);
            let data = [0x10, 0x7f, 0xffff_d000, 0xffff_fff0][((seed / 16) % 4) as usize];
            set_a(c, 0, slot);
            set_a(c, 1, MIDI_STATE);
            set_a(c, 2, 2);
            set_a(c, 3, data);
        }
    );

    // SNDMIDI_Init: random tables, random hook word.
    typed_test!(
        midi_init_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_midi_init,
        3,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003b_97d8);
            midi_fixture(c, &mut r, 0, 0, 0);
            put(c, MIDI_RESTORE_HOOK, r.next_u32());
            put(c, MIDI_VOICE_NEXT, r.next_u32());
        }
    );

    // SNDMIDI_StopAll: SNDMIDI_Stop on each of the sixteen handles.
    typed_test!(
        midi_stop_all_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_midi_stop_all,
        4,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003b_98c0);
            midi_fixture(c, &mut r, 0, 0, 0);
        }
    );

    /// A sequence record `slot` with status `status`, `GetSlot` answering `slot` (`bad`: -8).
    fn midi_slot(c: &mut Cpu, slot: u32, bad: bool, status: u8) -> u32 {
        script(c, MIDI_GET_SLOT, &[if bad { 0xffff_fff8 } else { slot }]);
        let seq = seq_addr(slot);
        c.bus.write8(seq + SQ_STATUS, status);
        seq
    }

    // SNDMIDI_Stop: a bad handle, an idle slot, a stopped one with live and dead voice handles.
    typed_test!(
        midi_stop_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_midi_stop,
        64,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003b_9920);
            let slot = seed % 16;
            midi_fixture(c, &mut r, slot, 0, 0);
            let case = (seed / 16) % 4;
            midi_slot(c, slot, case == 0, [3, 0, 2, 5][case as usize]);
            set_a(c, 0, ptr_like(&mut r));
        }
    );

    // SNDMIDI_SetPitch: a bad handle, the same pitch, a sequence that is not playing, a playing
    // one (pitch with bits above 16: stored truncated).
    typed_test!(
        midi_set_pitch_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_midi_set_pitch,
        64,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003b_9b68);
            let slot = seed % 16;
            midi_fixture(c, &mut r, slot, 0, 0);
            let case = (seed / 16) % 4;
            let seq = midi_slot(c, slot, case == 0, if case == 2 { 2 } else { 3 });
            let pitch = if case == 1 {
                c.bus.read16(seq + SQ_PITCH) as u32
            } else {
                r.next_u32() & 0x1_ffff
            };
            set_a(c, 0, ptr_like(&mut r));
            set_a(c, 1, pitch);
        }
    );

    // SNDMIDI_SetPan: as SetPitch, with the voices' channel pans added to the azimuth.
    typed_test!(
        midi_set_pan_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_midi_set_pan,
        64,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003b_9c20);
            let slot = seed % 16;
            midi_fixture(c, &mut r, slot, 0, 0);
            let case = (seed / 16) % 4;
            let seq = midi_slot(c, slot, case == 0, if case == 2 { 2 } else { 3 });
            let pan = if case == 1 {
                c.bus.read16(seq + SQ_AZIMUTH) as u32
            } else {
                r.next_u32() & 0x1_ffff
            };
            set_a(c, 0, ptr_like(&mut r));
            set_a(c, 1, pan);
        }
    );

    // SNDMIDI_Resume: a bad handle, a paused sequence (5, becomes 3), another status; the lock,
    // the status call and the unlock in order.
    typed_test!(
        midi_resume_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_midi_resume,
        24,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003b_9dc8);
            let slot = (seed / 3) % 16;
            midi_fixture(c, &mut r, slot, 0, 0);
            let case = seed % 3;
            midi_slot(c, slot, case == 0, if case == 1 { 5 } else { 2 });
            script(c, MIDI_GET_STATUS, &[r.next_u32() % 8]);
            set_a(c, 0, ptr_like(&mut r));
        }
    );

    // SNDMIDI_SetVolume: a bad handle, an unchanged volume, a sequence that is not playing, a
    // playing one (the voices' channel volumes scaled).
    typed_test!(
        midi_set_volume_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_midi_set_volume,
        64,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003b_9e48);
            let slot = seed % 16;
            midi_fixture(c, &mut r, slot, 0, 0);
            let case = (seed / 16) % 4;
            let seq = midi_slot(c, slot, case == 0, if case == 2 { 2 } else { 3 });
            let volume = r.next_u32() & 0x7fff;
            if case == 1 {
                put(c, seq + SQ_VOL, volume << 16);
            }
            set_a(c, 0, ptr_like(&mut r));
            set_a(c, 1, volume);
        }
    );

    // SNDMIDI_FadeVolume: a bad handle, a sequence that is not playing, a playing one with
    // frames 5, 1, 0 and negative.
    typed_test!(
        midi_fade_volume_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_midi_fade_volume,
        64,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003b_9f38);
            let slot = seed % 16;
            midi_fixture(c, &mut r, slot, 0, 0);
            let case = (seed / 16) % 4;
            midi_slot(c, slot, case == 0, if case == 1 { 2 } else { 3 });
            let frames = [5, 1, 0, 0xffff_fff0][((seed / 4) % 4) as usize];
            set_a(c, 0, ptr_like(&mut r));
            set_a(c, 1, frames);
            set_a(c, 2, r.next_u32() & 0x7fff);
        }
    );

    // SNDMIDI_GetStatus: a bad handle, a status other than 3 (also a negative byte), 3 with the
    // fade step 0 (3) and nonzero (6).
    typed_test!(
        midi_get_status_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_midi_get_status,
        32,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003b_9fc8);
            let slot = (seed / 4) % 16;
            midi_fixture(c, &mut r, slot, 0, 0);
            let case = seed % 4;
            let status = [3, [2, 0xfe][((seed / 2) % 2) as usize], 3, 3][case as usize];
            let seq = midi_slot(c, slot, case == 0, status);
            put(
                c,
                seq + SQ_FADE,
                if case == 3 { r.next_u32() | 1 } else { 0 },
            );
            set_a(c, 0, ptr_like(&mut r));
        }
    );

    const PATH_PLAYER: u32 = DATA + 0x1_0000;
    const PATH_EVENT: u32 = DATA + 0x7000;

    // PATHI_copyevent: no held events or a few at random places (below the buffer, inside it,
    // past it), the event fitting; held events filling the buffer (two of 0x400 bytes) so the
    // event does not fit, with the debug flags set (message) and not.
    typed_test!(
        path_copy_event_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_path_copy_event,
        64,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003d_2068);
            put(c, PATH_SELECTED_PLAYER, PATH_PLAYER);
            let case = seed % 4;
            let slots = PATH_PLAYER + 0xdc;
            for i in 0..16 {
                put(c, slots + 4 * i, 0);
            }
            if case >= 2 {
                put(c, slots, PATH_PLAYER + 0x11c);
                c.bus.write16(PATH_PLAYER + 0x11c + 0xe, 0x3f);
                put(c, slots + 4, PATH_PLAYER + 0x520);
                c.bus.write16(PATH_PLAYER + 0x520 + 0xe, 0x3f | 0x40);
            } else {
                for i in 0..16 {
                    let at = match r.next_u32() % 4 {
                        0 => 0,
                        1 => PATH_PLAYER + 0x10,
                        2 => PATH_PLAYER + 0x11c + 0x40 * (r.next_u32() % 0x20),
                        _ => PATH_PLAYER + 0x1000,
                    };
                    put(c, slots + 4 * i, at);
                    if at != 0 {
                        c.bus.write16(at + 0xe, (r.next_u32() % 4) as u16);
                    }
                }
            }
            let size_units = if case == 1 { 0x3f } else { r.next_u32() % 8 };
            c.bus.write16(PATH_EVENT + 0xe, size_units as u16 | 0x80);
            put(
                c,
                PATH_DEBUG_FLAGS,
                [0x120, 0x1, 0x120, 0x21][case as usize],
            );
            set_a(c, 0, PATH_EVENT);
        }
    );

    // PendingItem_Bit26: no pending events, a match by number and item type (bit 26 set and
    // clear), a number match without the item type, an event with count 0, pending events of
    // other numbers.
    typed_test!(
        pending_item_flag_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_pending_item_flag,
        96,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003d_2138);
            put(c, PATH_SELECTED_PLAYER, PATH_PLAYER);
            let key = (seed % 5) as u8;
            c.bus.write8(PATH_EVENT + 0xc, key);
            for i in 0..16u32 {
                let obj = DATA + 0x9000 + 0x100 * i;
                let at = if r.next_u32() % 4 == 0 { 0 } else { obj };
                put(c, PATH_PLAYER + 0xdc + 4 * i, at);
                c.bus
                    .write8(obj + 0xc, if r.next_u32() % 3 != 0 { key } else { key + 1 });
                c.bus.write16(
                    obj + 0xe,
                    (r.next_u32() % 8) as u16 | ((r.next_u32() % 2) << 6) as u16,
                );
                for j in 0..8 {
                    let item = obj + 0x10 + 0x10 * j;
                    c.bus.write8(item + 9, (r.next_u32() % 4) as u8);
                    put(c, item + 8, r.next_u32());
                }
            }
            set_a(c, 0, PATH_EVENT);
            set_a(c, 1, (seed / 5) % 4);
        }
    );

    /// The unit lists every function once.
    #[test]
    fn typed_lists_every_function() {
        assert_eq!(TYPED.len(), 69);
        let mut seen = std::collections::BTreeSet::new();
        for (a, _, _) in TYPED {
            assert!(seen.insert(*a), "{a:#x} listed twice");
        }
    }

    /// A scanline a round, `pc` put back after an event, the halt after 0xff_ffff rounds.
    #[test]
    fn wait_round_lets_a_scanline_pass() {
        use crate::waits::testing::{LINE, NEVER, watch};
        let mut c = crate::difftest::fresh();
        c.pc = 0x1234;
        let w = watch(
            &mut c,
            40_000,
            |_, _| {},
            |c| {
                let mut rounds = 0;
                for _ in 0..6 {
                    assert!(wait_round(c, &mut rounds, "stuck").is_ok());
                }
            },
        );
        assert_eq!(w.events, [(3 * LINE, 0x1234), (6 * LINE, 0x1234)]);
        assert_eq!((w.halts.len(), w.end.1), (0, 0x1234));
        c.pc = 0x1234;
        let w = watch(
            &mut c,
            NEVER,
            |_, _| {},
            |c| {
                let mut rounds = 0;
                while wait_round(c, &mut rounds, "stuck").is_ok() {}
            },
        );
        assert_eq!(w.halts, [(0xff_ffff * LINE, 0x1234, "stuck".into())]);
        assert_eq!(w.end, (0xff_ffff * LINE, 0x1234));
    }
}
