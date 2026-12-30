//! The EA file layer's CD driver and the EA thread, mutex and timer services as typed Rust
//! (`target/gate/native/n1/list-n1-eafile.txt`), without a kernel thread, semaphore or alarm:
//!
//! - the CD state block (`0x519c40`, [`CD`]) keeps its address and layout; its semaphore and
//!   read-thread id words (`+0xc`, `+8`) are no longer written, the semaphore was only
//!   signalled (the read thread, `EAFile_CdReadThread` 0x3e3be0, is inert and not created);
//! - a delay is `EAFile_DelayTicks` (0x3e35b0, which advances the clock and delivers due events);
//!   the alarm services are gone;
//! - a mutex is its two counter words (`EAMutex_Lock/Unlock` are the owner/depth words of
//!   `game/lib/mutex.rs`), the main thread's id is 1;
//! - `EAThread_Create` starts a job (`Hooks::start_job`); `EAThread_Destroy` and `EAThread_Exit`
//!   end a job (`Hooks::end_job`; ending the caller's own job unwinds its register-level code),
//!   `EAThread_WaitForExit` polls `Hooks::job_alive` while time passes;
//! - `EATimer_Init` asks the machine for the library tick (`Hooks::tick_timer`: the handler
//!   `EATimer_Rcnt1Handler` every compare period) in place of timer 1 and INTC 10, and takes
//!   the video mode from what the machine is (NTSC) instead of measuring it with timer 0.
//!
//! Callees with guest-pointer interfaces are called by address (`gcall`). The path-result
//! wrappers call their producers' Rust result cores directly; only those producers' existing
//! interop buffers remain in guest memory.
//!
//! Guest stack: only buffers whose address a callee gets are guest memory, lent with
//! `scratch::lend`; everything else is a Rust value. A lent block keeps the compiled frame's size
//! and the buffers' offsets in it, so each buffer sits where the old frame had it: some callees
//! keep the address (the chunked transfer's job, an open's handle word) and the fixtures address
//! the buffers there (the `side` effects at `SP - frame`, offsets from the callee's `sp`).

/// `sceOpen`, `sceClose`, `sceRead` (the host file calls), libc `memcpy`, `qsort`, `bsearch`.
#[cfg(test)]
const SCE_OPEN: u32 = 0x0042_7d60;
#[cfg(test)]
const SCE_CLOSE: u32 = 0x0042_7fe8;
#[cfg(test)]
const SCE_READ: u32 = 0x0042_83a0;
use crate::abi::{arg, ret, set_ret};
use crate::call::{Unwound, gcall};
use crate::waits::{pass_scanlines, wait_round};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::{UNWIND, sx};
use ssx3_ee_rt::exec::Ctx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::{TickTimer, Time};
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::scratch::lend;

/// The replacements of this unit: (address, register adapter, name).
/// EAFile_PathExists called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_path_exists(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00317f38;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_path_exists)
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
        guest_ret(c, |c| ea_file_path_exists(c, a).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_GetPathSize called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_get_path_size(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00317f98;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_get_path_size)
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
        guest_ret(c, |c| ea_file_get_path_size(c, a).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_GetRequestStatus called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_get_request_status(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003dce90;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_get_request_status)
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
        let req = x0;
        let v = ea_file_get_request_status(c, req);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_SetRequestPriority called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_set_request_priority(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003dcfc0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_set_request_priority)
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
        let (req, priority) = (x0, x1);
        guest_ret(c, |c| {
            ea_file_set_request_priority(c, req, priority).map(|_| None)
        });
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_WaitRequest called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_wait_request(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003dd1d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_wait_request)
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
        let req = x0;
        guest_ret(c, |c| ea_file_wait_request(c, req).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_ReleaseRequest called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_release_request(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003dd310;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_release_request)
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
        let req = x0;
        guest_ret(c, |c| ea_file_release_request(c, req).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_ServiceQueue called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_service_queue(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ddfa8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_service_queue)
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
        let req = x0;
        guest_ret(c, |c| eafile_service_queue(c, req).map(|_| None));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_CompleteRequest called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_complete_request(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003de420;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_complete_request)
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
        guest_ret(c, |c| ea_file_complete_request(c, a).map(|_| None));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_AllocRequest called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_alloc_request(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003de670;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_alloc_request)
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
        guest_ret(c, |c| ea_file_alloc_request(c).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_AllocFileHandle called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_alloc_file_handle(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003de800;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_alloc_file_handle)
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
        guest_ret(c, |c| ea_file_alloc_file_handle(c).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_FreeFileHandle called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_free_file_handle(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003de8c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_free_file_handle)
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
        guest_ret(c, |c| ea_file_free_file_handle(c, handle).map(|_| None));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_StrICmp called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_str_icmp(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e2490;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_str_icmp)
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
        let (a, b) = (x0, x1);
        let v = eafile_str_icmp(c, a, b);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_PlatformClose called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_platform_close(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e32f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_platform_close)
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
        guest_ret(c, |c| ea_file_platform_close(c, a).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_PlatformGetSize called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_platform_get_size(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e34e8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_platform_get_size)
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
        guest_ret(c, |c| ea_file_platform_get_size(c, a).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_PlatformGetLsn called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_platform_get_lsn(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e3538;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_platform_get_lsn)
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
        guest_ret(c, |c| ea_file_platform_get_lsn(c, a).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_DelayTicks called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_delay_ticks(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e35b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_delay_ticks)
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
        let ticks = x0;
        ea_file_delay_ticks(c, ticks);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_CdReset called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_cd_reset(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e3618;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_cd_reset)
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
        guest_ret(c, |c| ea_file_cd_reset(c).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_CdInit called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_cd_init(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e4040;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_cd_init)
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
        let (n, files) = (x0, x1);
        guest_ret(c, |c| ea_file_cd_init(c, n, files).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// THREAD_yieldticks called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_yieldticks(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e52b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_yieldticks)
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
        let ticks = x0 as i32;
        guest_ret(c, |c| thread_yieldticks(c, ticks).map(|_| None));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAThread_Yield called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_thread_yield(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e5398;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_thread_yield)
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
        let ms = x0 as i32;
        guest_ret(c, |c| ea_thread_yield(c, ms).map(|_| None));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAThread_IsCurrent called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_thread_is_current(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e5440;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_thread_is_current)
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
        let t = x0;
        let v = ea_thread_is_current(c, t);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAMutex_Init called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_mutex_init(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e5698;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_mutex_init)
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
        let m = x0;
        let v = ea_mutex_init(c, m);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAMutex_Destroy called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_mutex_destroy(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e56e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_mutex_destroy)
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
        let m = x0;
        ea_mutex_destroy(c, m);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_EmptyStub called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_empty_stub(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00317fc0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_empty_stub)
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
        ea_file_empty_stub();
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_CdMountDisc called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_cd_mount_disc(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e3d78;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_cd_mount_disc)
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
        guest_ret(c, |c| ea_file_cd_mount_disc(c).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_CdShutdown called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_cd_shutdown(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e44b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_cd_shutdown)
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
        guest_ret(c, |c| ea_file_cd_shutdown(c).map(|_| None));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_QueueSignalStub called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_queue_signal_stub(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003de668;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_queue_signal_stub)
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
        ea_file_queue_signal_stub(c);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_Init called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_init(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003dcc88;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_init)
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
        let a: [u32; 4] = [x0, x1, x2, x3];
        guest_ret(c, |c| ea_file_init(c, a[0], a[1], a[2], a[3]).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_CalcMemSize called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_calc_mem_size(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003dcd98;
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
        let a: [u32; 3] = [x0, x1, x2];
        let v = ea_file_calc_mem_size(c, a[0], a[1], a[2]);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_QueueOpen called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_queue_open(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003dd4e8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_queue_open)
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
        let a: [u32; 4] = [x0, x1, x2, x3];
        guest_ret(c, |c| {
            ea_file_queue_open(c, a[0], a[1], a[2], a[3]).map(Some)
        });
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_QueueClose called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_queue_close(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003dd5a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_queue_close)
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
        let a: [u32; 3] = [x0, x1, x2];
        guest_ret(c, |c| ea_file_queue_close(c, a[0], a[1], a[2]).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_CallWithPriority called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_call_with_priority(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003dddf0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_call_with_priority)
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
        let a: [u32; 4] = [x0, x1, x2, x3];
        guest_ret(c, |c| {
            ea_file_call_with_priority(c, a[0], a[2], a[3]).map(Some)
        });
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_Open called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_open(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003debf0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_open)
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
        let a: [u32; 4] = [x0, x1, x2, x3];
        guest_ret(c, |c| ea_file_open(c, a[0], a[1], a[2], a[3]).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_Close called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_close(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003deca0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_close)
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
        let a: [u32; 2] = [x0, x1];
        guest_ret(c, |c| ea_file_close(c, a[0], a[1]).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_GetSize called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_get_size(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003decf8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_get_size)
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
        let a: [u32; 2] = [x0, x1];
        guest_ret(c, |c| ea_file_get_size(c, a[0], a[1]).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_MountBig called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_mount_big(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ded50;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_mount_big)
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
        let a: [u32; 4] = [x0, x1, x2, x3];
        guest_ret(c, |c| {
            ea_file_mount_big(c, a[0], a[1], a[2], a[3]).map(Some)
        });
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_UnmountBig called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_unmount_big(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003dedc0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_unmount_big)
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
        let a: [u32; 2] = [x0, x1];
        guest_ret(c, |c| ea_file_unmount_big(c, a[0], a[1]).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_Exists called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_exists(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003dee18;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_exists)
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
        let a: [u32; 2] = [x0, x1];
        guest_ret(c, |c| ea_file_exists(c, a[0], a[1]).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_LoadFileEx called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_load_file_ex(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e18c8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_load_file_ex)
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
        let a: [u32; 2] = [x0, x1];
        guest_ret(c, |c| ea_file_load_file_ex(c, a[0], a[1]).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_LoadFile called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_load_file(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e1908;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_load_file)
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
        let a: [u32; 2] = [x0, x1];
        guest_ret(c, |c| ea_file_load_file(c, a[0], a[1]).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_LoadFileGetSize called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_load_file_get_size(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e1a70;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_load_file_get_size)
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
        let a: [u32; 3] = [x0, x1, x2];
        guest_ret(c, |c| {
            ea_file_load_file_get_size(c, a[0], a[1], a[2]).map(Some)
        });
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_LoadFileIntoEx called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_load_file_into_ex(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e1b68;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_load_file_into_ex)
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
        let a: [u32; 3] = [x0, x1, x2];
        guest_ret(c, |c| {
            ea_file_load_file_into_ex(c, a[0], a[1], a[2]).map(Some)
        });
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_LoadFileInto called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_load_file_into(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e1bb8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_load_file_into)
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
        let a: [u32; 3] = [x0, x1, x2];
        guest_ret(c, |c| ea_file_load_file_into(c, a[0], a[1], a[2]).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_LoadBigHeaderEx called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_load_big_header_ex(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e1ec8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_load_big_header_ex)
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
        let a: [u32; 2] = [x0, x1];
        guest_ret(c, |c| ea_file_load_big_header_ex(c, a[0], a[1]).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_LoadDecompressed called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_load_decompressed(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e2190;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_load_decompressed)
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
        let a: [u32; 2] = [x0, x1];
        guest_ret(c, |c| ea_file_load_decompressed(c, a[0], a[1]).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_LoadDecompressedInto called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_load_decompressed_into(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e2310;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_load_decompressed_into)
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
        let a: [u32; 3] = [x0, x1, x2];
        guest_ret(c, |c| {
            ea_file_load_decompressed_into(c, a[0], a[1], a[2]).map(Some)
        });
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_LoadDecompressedIntoThunk called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_load_decompressed_into_thunk(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e2470;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_load_decompressed_into_thunk)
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
        let a: [u32; 3] = [x0, x1, x2];
        guest_ret(c, |c| {
            ea_file_load_decompressed_into_thunk(c, a[0], a[1], a[2]).map(Some)
        });
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_PlatformInit called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_platform_init(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e3020;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_platform_init)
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
        let a: [u32; 2] = [x0, x1];
        guest_ret(c, |c| ea_file_platform_init(c, a[0], a[1]).map(|_| None));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_ResolvePath called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_resolve_path(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e3098;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_resolve_path)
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
        let a: [u32; 3] = [x0, x1, x2];
        guest_ret(c, |c| {
            ea_file_resolve_path(c, a[0], a[1], a[2]).map(|_| None)
        });
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_PlatformOpen called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_platform_open(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e3208;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_platform_open)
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
        let a: [u32; 3] = [x0, x1, x2];
        guest_ret(c, |c| ea_file_platform_open(c, a[0], a[1], a[2]).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_PlatformWrite called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_platform_write(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e3478;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_platform_write)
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
        let a: [u32; 4] = [x0, x1, x2, x3];
        guest_ret(c, |c| {
            ea_file_platform_write(c, a[0], a[1], a[2], a[3]).map(Some)
        });
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_HashName called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_hash_name(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e36f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_hash_name)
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
        let a: [u32; 2] = [x0, x1];
        guest_ret(c, |c| ea_file_hash_name(c, a[0], a[1]).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_CdScanDir called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_cd_scan_dir(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e3758;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_cd_scan_dir)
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
        let a: [u32; 2] = [x0, x1];
        guest_ret(c, |c| ea_file_cd_scan_dir(c, a[0], a[1]).map(|_| None));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_CdBuildHashTable called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_cd_build_hash_table(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e39a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_cd_build_hash_table)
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
        let a: [u32; 4] = [x0, x1, x2, x3];
        guest_ret(c, |c| {
            ea_file_cd_build_hash_table(c, a[0], a[1], a[2], a[3]).map(Some)
        });
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_CdLookup called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_cd_lookup(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e4508;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_cd_lookup)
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
        let a: [u32; 3] = [x0, x1, x2];
        guest_ret(c, |c| ea_file_cd_lookup(c, a[0], a[1], a[2]).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_CdGetEntry called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_cd_get_entry(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e48d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_cd_get_entry)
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
        let a: [u32; 4] = [x0, x1, x2, x3];
        guest_ret(c, |c| {
            ea_file_cd_get_entry(c, a[0], a[1], a[2], a[3]).map(Some)
        });
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAThread_Destroy called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_thread_destroy(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e51a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_thread_destroy)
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
        let thread = ThreadRef::from_reg(ssx3_ee_rt::cpu::sx(x0));
        let ended = ea_thread_destroy(c, thread);
        set_ret(c, ended.result());
        match ended {
            Ended::Caller(_) => unwind_ended(c, EA_THREAD_DESTROY),
            _ => ret(c),
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003e_4040, adapt_cd_init, "EAFile_CdInit"),
    (0x003e_3ad8, adapt_cd_signal, "EAFile_CdSignal"),
    (0x003e_4648, adapt_cd_read, "EAFile_CdRead"),
    (0x003e_3d78, adapt_cd_mount_disc, "EAFile_CdMountDisc"),
    (0x003e_44b0, adapt_cd_shutdown, "EAFile_CdShutdown"),
    (0x003e_3588, adapt_alarm_handler, "EAFile_AlarmHandler"),
    (0x003e_3b00, adapt_cd_issue_read, "EAFile_CdIssueRead"),
    (0x003e_5698, adapt_mutex_init, "EAMutex_Init"),
    (0x003e_56e0, adapt_mutex_destroy, "EAMutex_Destroy"),
    (0x003e_5018, adapt_thread_init_main, "EAThread_InitMain"),
    (0x003e_5068, adapt_thread_shutdown, "EAThread_Shutdown"),
    (0x003e_50c8, adapt_thread_create, "EAThread_Create"),
    (0x003e_51a0, adapt_thread_destroy, "EAThread_Destroy"),
    (0x003e_52b0, adapt_yieldticks, "THREAD_yieldticks"),
    (0x003e_5290, adapt_wakeup_alarm, "EAThread_WakeupAlarm"),
    (0x003e_5398, adapt_thread_yield, "EAThread_Yield"),
    (0x003e_55e0, adapt_wait_for_exit, "EAThread_WaitForExit"),
    (0x003e_5678, adapt_thread_exit, "EAThread_Exit"),
    (0x003e_4af0, adapt_timer_init, "EATimer_Init"),
    (0x003e_5440, adapt_thread_is_current, "EAThread_IsCurrent"),
    (
        0x003e_5498,
        adapt_thread_get_priority,
        "EAThread_GetPriority",
    ),
    (
        0x003e_5508,
        adapt_thread_set_priority,
        "EAThread_SetPriority",
    ),
    (0x003e_5580, adapt_thread_is_finished, "EAThread_IsFinished"),
    (0x003e_3be0, adapt_cd_read_thread, "EAFile_CdReadThread"),
    (0x003d_d310, adapt_release_request, "EAFile_ReleaseRequest"),
    (0x003e_2490, adapt_str_icmp, "EAFile_StrICmp"),
    (0x003d_d648, adapt_queue_read, "EAFile_QueueRead"),
    (0x003d_e670, adapt_alloc_request, "EAFile_AllocRequest"),
    (0x003d_d4e8, adapt_queue_open, "EAFile_QueueOpen"),
    (0x003d_d5a0, adapt_queue_close, "EAFile_QueueClose"),
    (
        0x003d_e800,
        adapt_alloc_file_handle,
        "EAFile_AllocFileHandle",
    ),
    (0x003d_e8c0, adapt_free_file_handle, "EAFile_FreeFileHandle"),
    (0x003d_dfa8, adapt_service_queue, "EAFile_ServiceQueue"),
    (0x003d_cbd8, adapt_startup, "EAFile_Startup"),
    (0x003d_cc88, adapt_init, "EAFile_Init"),
    (0x003d_cd98, adapt_calc_mem_size, "EAFile_CalcMemSize"),
    (
        0x003d_ce90,
        adapt_get_request_status,
        "EAFile_GetRequestStatus",
    ),
    (
        0x003d_cf10,
        adapt_get_request_result,
        "EAFile_GetRequestResult",
    ),
    (
        0x003d_cf40,
        adapt_get_request_bytes,
        "EAFile_GetRequestBytes",
    ),
    (
        0x003d_cfc0,
        adapt_set_request_priority,
        "EAFile_SetRequestPriority",
    ),
    (0x003d_d148, adapt_cancel_request, "EAFile_CancelRequest"),
    (0x003d_d1d8, adapt_wait_request, "EAFile_WaitRequest"),
    (0x003d_d438, adapt_queue_exists, "EAFile_QueueExists"),
    (0x003d_d720, adapt_queue_write, "EAFile_QueueWrite"),
    (0x003d_d7e0, adapt_queue_get_size, "EAFile_QueueGetSize"),
    (0x003d_d878, adapt_queue_nop, "EAFile_QueueNop"),
    (
        0x003d_d8e8,
        adapt_on_big_header_read,
        "EAFile_OnBigHeaderRead",
    ),
    (0x003d_da10, adapt_on_big_opened, "EAFile_OnBigOpened"),
    (0x003d_dac0, adapt_queue_mount_big, "EAFile_QueueMountBig"),
    (0x003d_dc00, adapt_on_big_unmounted, "EAFile_OnBigUnmounted"),
    (
        0x003d_dc30,
        adapt_queue_unmount_big,
        "EAFile_QueueUnmountBig",
    ),
    (
        0x003d_ddf0,
        adapt_call_with_priority,
        "EAFile_CallWithPriority",
    ),
    (0x003d_de50, adapt_set_priority, "EAFile_SetPriority"),
    (0x003d_de78, adapt_set_root_path, "EAFile_SetRootPath"),
    (0x003d_df80, adapt_get_root_path, "EAFile_GetRootPath"),
    (0x003d_e4d0, adapt_parse_big_path, "EAFile_ParseBigPath"),
    (
        0x003d_e668,
        adapt_queue_signal_stub,
        "EAFile_QueueSignalStub",
    ),
    (0x003d_e928, adapt_get_settings, "EAFile_GetSettings"),
    (0x003d_e9b8, adapt_set_settings, "EAFile_SetSettings"),
    (
        0x003d_ea48,
        adapt_on_chunk_transferred,
        "EAFile_OnChunkTransferred",
    ),
    (
        0x003d_eb50,
        adapt_transfer_chunked,
        "EAFile_TransferChunked",
    ),
    (0x003d_ebf0, adapt_open, "EAFile_Open"),
    (0x003d_ec60, adapt_read, "EAFile_Read"),
    (0x003d_eca0, adapt_close, "EAFile_Close"),
    (0x003d_ecf8, adapt_get_size, "EAFile_GetSize"),
    (0x003d_ed50, adapt_mount_big, "EAFile_MountBig"),
    (0x003d_edc0, adapt_unmount_big, "EAFile_UnmountBig"),
    (0x003d_ee18, adapt_exists, "EAFile_Exists"),
    (0x003e_1700, adapt_exists_default, "EAFile_ExistsDefault"),
    (
        0x003e_1728,
        adapt_get_file_size_worker,
        "EAFile_GetFileSizeWorker",
    ),
    (0x003e_1798, adapt_get_file_size_ex, "EAFile_GetFileSizeEx"),
    (0x003e_17d8, adapt_get_file_size, "EAFile_GetFileSize"),
    (0x003e_1810, adapt_load_file_worker, "EAFile_LoadFileWorker"),
    (0x003e_18c8, adapt_load_file_ex, "EAFile_LoadFileEx"),
    (0x003e_1908, adapt_load_file, "EAFile_LoadFile"),
    (
        0x003e_1948,
        adapt_load_file_get_size_worker,
        "EAFile_LoadFileGetSizeWorker",
    ),
    (
        0x003e_1a10,
        adapt_load_file_get_size_ex,
        "EAFile_LoadFileGetSizeEx",
    ),
    (
        0x003e_1a70,
        adapt_load_file_get_size,
        "EAFile_LoadFileGetSize",
    ),
    (
        0x003e_1ad0,
        adapt_load_file_into_worker,
        "EAFile_LoadFileIntoWorker",
    ),
    (
        0x003e_1b68,
        adapt_load_file_into_ex,
        "EAFile_LoadFileIntoEx",
    ),
    (0x003e_1bb8, adapt_load_file_into, "EAFile_LoadFileInto"),
    (
        0x003e_1c00,
        adapt_load_files_worker,
        "EAFile_LoadFilesWorker",
    ),
    (0x003e_1c98, adapt_load_files_ex, "EAFile_LoadFilesEx"),
    (0x003e_1d00, adapt_load_files, "EAFile_LoadFiles"),
    (
        0x003e_1d68,
        adapt_load_big_header_worker,
        "EAFile_LoadBigHeaderWorker",
    ),
    (
        0x003e_1ec8,
        adapt_load_big_header_ex,
        "EAFile_LoadBigHeaderEx",
    ),
    (0x003e_1f08, adapt_load_big_header, "EAFile_LoadBigHeader"),
    (
        0x003e_2130,
        adapt_get_unpacked_size,
        "EAFile_GetUnpackedSize",
    ),
    (
        0x003e_2168,
        adapt_read_unpacked_size,
        "EAFile_ReadUnpackedSize",
    ),
    (
        0x003e_2190,
        adapt_load_decompressed,
        "EAFile_LoadDecompressed",
    ),
    (
        0x003e_22f0,
        adapt_load_decompressed_thunk,
        "EAFile_LoadDecompressedThunk",
    ),
    (
        0x003e_2310,
        adapt_load_decompressed_into,
        "EAFile_LoadDecompressedInto",
    ),
    (
        0x003e_2470,
        adapt_load_decompressed_into_thunk,
        "EAFile_LoadDecompressedIntoThunk",
    ),
    (0x003e_3020, adapt_platform_init, "EAFile_PlatformInit"),
    (0x003e_3098, adapt_resolve_path, "EAFile_ResolvePath"),
    (0x003e_3478, adapt_platform_write, "EAFile_PlatformWrite"),
    (0x003e_3538, adapt_platform_get_lsn, "EAFile_PlatformGetLsn"),
    (0x003e_35b0, adapt_delay_ticks, "EAFile_DelayTicks"),
    (0x003e_36f8, adapt_hash_name, "EAFile_HashName"),
    (
        0x003e_39a8,
        adapt_cd_build_hash_table,
        "EAFile_CdBuildHashTable",
    ),
    (0x003e_4000, adapt_cd_remount, "EAFile_CdRemount"),
    (0x003e_4508, adapt_cd_lookup, "EAFile_CdLookup"),
    (0x003e_48d8, adapt_cd_get_entry, "EAFile_CdGetEntry"),
    (0x003e_4968, adapt_cd_find_entry, "EAFile_CdFindEntry"),
    (0x0031_7f38, adapt_path_exists, "EAFile_PathExists"),
    (
        0x0031_7f60,
        adapt_get_path_size_checked,
        "EAFile_GetPathSizeChecked",
    ),
    (0x0031_7f98, adapt_get_path_size, "EAFile_GetPathSize"),
    (0x0031_7fc0, adapt_empty_stub, "EAFile_EmptyStub"),
    (
        0x0031_7fc8,
        adapt_empty_stub_wrapper,
        "EAFile_EmptyStub_Wrapper",
    ),
    (0x003d_ec80, adapt_write, "EAFile_Write"),
    (0x003e_3618, adapt_cd_reset, "EAFile_CdReset"),
    (0x003e_3758, adapt_cd_scan_dir, "EAFile_CdScanDir"),
    (0x003e_3968, adapt_cd_compare_hash, "EAFile_CdCompareHash"),
    (0x003d_cde0, adapt_shutdown, "EAFile_Shutdown"),
    (0x003e_1f48, adapt_host_write_file, "EAFile_HostWriteFile"),
    (
        0x003e_2030,
        adapt_host_write_file_checked,
        "EAFile_HostWriteFileChecked",
    ),
    (
        0x003d_e420,
        adapt_complete_request,
        "EAFile_CompleteRequest",
    ),
    (0x003e_3208, adapt_platform_open, "EAFile_PlatformOpen"),
    (0x003e_32f8, adapt_platform_close, "EAFile_PlatformClose"),
    (
        0x003e_33b0,
        adapt_host_read_service,
        "EAFile_HostReadService",
    ),
    (
        0x003e_34e8,
        adapt_platform_get_size,
        "EAFile_PlatformGetSize",
    ),
];

// ---------------------------------------------------------------------------
// Layout.

/// The CD state block (`CDVD_state`, 0x40 bytes).
pub const CD: u32 = 0x0051_9c40;
/// Flags: bit 0 the step reads into the sector buffer, bit 1 reading, bit 2 failed.
const CD_FLAGS: u32 = CD;
/// Number of files in the table.
const CD_COUNT: u32 = CD + 4;
/// Thread id and semaphore id words: no longer written.
#[allow(dead_code)]
const CD_TID: u32 = CD + 8;
#[allow(dead_code)]
const CD_SEMA: u32 = CD + 0xc;
/// Read retries left.
const CD_RETRIES: u32 = CD + 0x10;
/// The sector in the sector buffer.
const CD_CACHED: u32 = CD + 0x14;
/// The hash table seed.
const CD_SORTED: u32 = CD + 0x18;
/// The read mode bytes handed to `sceCdRead`.
const CD_MODE: u32 = CD + 0x1c;
/// The read in progress: bytes of this step, bytes left, offset in the sector, sector, sectors of
/// this step, destination.
const CD_READ: u32 = CD + 0x20;
const R_STEP: u32 = CD_READ;
const R_REST: u32 = CD_READ + 4;
const R_PART: u32 = CD_READ + 8;
const R_LBA: u32 = CD_READ + 0xc;
const R_NSECT: u32 = CD_READ + 0x10;
const R_BUF: u32 = CD_READ + 0x14;
/// Sector of the next sector-buffer read (`CdReset` and the directory scan read it).
const CD_LBA: u32 = CD + 0x2c;
/// The file table.
const CD_FILES: u32 = CD + 0x38;
/// The sector buffer pointer.
const CD_SECTOR: u32 = CD + 0x3c;

/// The sector buffer (0x800 bytes) and the callback thread's stack word the library takes.
const SECTOR_BUFFER: u32 = 0x0051_9c80;
/// The directory path under construction.
const DIR_PATH: u32 = 0x0051_ec80;

/// The file system options (`gFileSysOpts`, 0x450c10): allocator, free, built-in file list.
const OPT_MALLOC: u32 = 0x0045_0c14;
const OPT_FREE: u32 = 0x0045_0c18;
const OPT_BUILTIN: u32 = 0x0045_0c30;
/// The CD settings: root directory name pointer, name length, drive mode.
const SET_ROOT: u32 = 0x0045_0c58;
const SET_NAMELEN: u32 = 0x0045_0c5c;
const SET_MMODE: u32 = 0x0045_0c60;
/// The directory entries under construction, their count and the hash seed option.
const DIR_ENTRIES: u32 = 0x0045_0c68;
const DIR_COUNT: u32 = 0x0045_0c6c;
const DIR_SEED: u32 = 0x0045_0c70;

/// The timer (`TIMER_*`): hblank rate, tick rate (ticks per interrupt), compare value,
/// interrupt count, handler id (`hTimerId`: now only an "installed" mark, [`TIMER_INSTALLED`]).
const TIMER_HBLANK_RATE: u32 = 0x0045_0da0;
const TIMER_TICK_RATE: u32 = 0x0045_0dc8;
const TIMER_IRQ_COUNT: u32 = 0x0045_0dcc;
const TIMER_COMPARE: u32 = 0x0045_0de0;
const TIMER_HANDLER_ID: u32 = 0x0045_0ddc;
/// What `EATimer_Init` writes to [`TIMER_HANDLER_ID`]: no kernel handler id exists any more, and
/// the readers (`EATimer_Init` itself, `EATimer_Shutdown`) only test it for nonzero.
const TIMER_INSTALLED: u32 = 1;
/// The main thread record: signature word and thread id.
const MAIN_THREAD: u32 = 0x0045_0df8;
/// The id of the thread the library treats as the current one (`EAThread_GetPriority` etc. with
/// a null thread), and the flag that selected the interrupt-context kernel calls.
const CURRENT_THREAD_ID: u32 = 0x0045_0dfc;
/// The "thread id" a record holds for the calling thread (`-1`).
const THREAD_SELF: u32 = 0xffff_ffff;
/// The library mutex.
const LIBRARY_MUTEX: u32 = 0x0051_ed88;
/// `PS2T`: the thread record signature.
const THREAD_SIGNATURE: u32 = 0x5053_3254;

// Register-level callees.
#[cfg(test)]
const SCE_CD_INIT: u32 = 0x0040_1718;
#[cfg(test)]
const SCE_CD_GET_DISK_TYPE: u32 = 0x0040_2268;
#[cfg(test)]
const SCE_CD_READ: u32 = 0x0040_1df8;
#[cfg(test)]
const SCE_CD_SYNC: u32 = 0x0040_13e8;
#[cfg(test)]
const SCE_CD_GET_ERROR: u32 = 0x0040_2300;
#[cfg(test)]
const STRCPY: u32 = 0x0041_66f4;
#[cfg(test)]
const STRLEN: u32 = 0x0041_6810;
#[cfg(test)]
const STRCAT: u32 = 0x0041_62d0;
const STRNCMP: u32 = 0x0041_6b18;
#[cfg(test)]
const EA_MEM_ZERO: u32 = 0x003e_6220;
#[cfg(test)]
const EA_MEM_COPY: u32 = 0x003e_6574;
#[cfg(test)]
const EA_FILE_CD_RESET: u32 = 0x003e_3618;
#[cfg(test)]
const EA_FILE_COMPLETE_REQUEST: u32 = 0x003d_e420;
#[cfg(test)]
const EA_FILE_DELAY_TICKS: u32 = 0x003e_35b0;
#[cfg(test)]
const EA_TIMER_ADD_CALLBACK: u32 = 0x003e_57f8;
#[cfg(test)]
const EA_TIMER_GET_TICK_RATE: u32 = 0x003e_5008;
#[cfg(test)]
const EA_TIMER_SET_VIDEO_MODE: u32 = 0x003e_6690;
const EA_ADD_SHUTDOWN_HANDLER: u32 = 0x003e_4a30;
/// `EATimer_GetTicks` (0x3e4e98, `TIMER_gettick`): the library tick count.
const EA_TIMER_GET_TICKS: u32 = 0x003e_4e98;
/// `EAThread_Destroy` (0x3e51a0), `EAThread_Exit` (0x3e5678): where an ended caller's
/// register-level code unwinds from (with [`UNWIND`]).
const EA_THREAD_DESTROY: u32 = 0x003e_51a0;
const EA_THREAD_EXIT: u32 = 0x003e_5678;
/// `EAThread_WaitForExit`'s poll loop head (0x3e5610): where its waits deliver events.
const WAIT_FOR_EXIT_HEAD: u32 = 0x003e_5610;
/// `EAFile_CdRemount` (0x3e4000): the sync task `CdInit` registers and `CdShutdown` removes.
const EA_FILE_CD_REMOUNT: u32 = 0x003e_4000;
/// `EAFile_CdSignal` (0x3e3ad8): the CD callback.
const EA_FILE_CD_SIGNAL: u32 = 0x003e_3ad8;
/// `EATimer_Rcnt1Handler` (0x3e4db8), `EATimer_Shutdown` (0x3e4d68).
const EA_TIMER_RCNT1_HANDLER: u32 = 0x003e_4db8;
const EA_TIMER_SHUTDOWN: u32 = 0x003e_4d68;
/// The string "Named_Dir" the directory table is allocated under.
const STR_NAMED_DIR: u32 = 0x0049_5de0;
/// The string "/".
const STR_SLASH: u32 = 0x0049_5df0;
/// The game's `gp` (thread parameter blocks name it).
const GAME_GP: u32 = 0x004a_30f0;

// ---------------------------------------------------------------------------
// Helpers.

/// Run a typed body as the register-level function it replaces: `ra` survives the calls the body
/// makes, the result goes to `v0`, and the function returns. A body that was unwound (a callee
/// that did not come back) leaves the machine as it is.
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

/// An unaligned little-endian word (`lwl` + `lwr`).
fn ulw(c: &mut Cpu, a: u32) -> u32 {
    let mut v = 0u32;
    for i in 0..4 {
        v |= (c.lbu(a.wrapping_add(i)) as u32) << (8 * i);
    }
    v
}

/// MIPS `div`'s quotient: a zero divisor gives -1 (1 for a negative dividend), no trap.
fn mips_div(n: i32, d: i32) -> i32 {
    if d == 0 {
        if n < 0 { 1 } else { -1 }
    } else if n == i32::MIN && d == -1 {
        i32::MIN
    } else {
        n / d
    }
}

/// A delay of `ticks` hsyncs (`EAFile_DelayTicks`: advances the clock, delivers due events).
fn delay(c: &mut Cpu, ticks: u32) -> Result<u32, Unwound> {
    call_adapt_delay_ticks(c, ticks & 0xffff)
}

/// Where a yield without a sleep lands: a place where due events are delivered (one job runs at
/// a time, so rotating the ready queue changes nothing else).
fn deliver_events(c: &mut Cpu) {
    if c.event_due() {
        let pc = c.pc;
        c.event();
        c.pc = pc;
    }
}

// ---------------------------------------------------------------------------
// EAFile_CdInit (0x3e4040).

/// `u32 EAFile_CdInit(u32 n, void *files)` (`CDVD_initFileSystem`): initialise the drive, read
/// the directory tree (or take the built-in list) into a temporary table of `n` entries, build
/// the sorted hash table of `files` from it and start the CD callback and the remount sync task.
/// Returns the number of files, or 0 when the drive or disc is wrong or there are more files
/// than `n`. The semaphore, the read thread and their id words are gone.
pub fn ea_file_cd_init(c: &mut Cpu, n: u32, files: u32) -> Result<u32, Unwound> {
    ssx3_game_libc::mem::call_ea_mem_set(c, CD, 0, 0x40)?;
    let entry_size = rw(c, SET_NAMELEN).wrapping_add(0xc);
    ssx3_game_libc::mem::call_ea_mem_set(c, files, 0, entry_size.wrapping_mul(n))?;
    if crate::cdvd::call_cd_init(c, 0)? == 0 {
        return Ok(0);
    }
    let mmode = rw(c, SET_MMODE);
    crate::cdvd::call_cd_mmode(c, mmode)?;
    crate::cdvd::call_cd_disk_ready(c, 0)?;
    let mut data_disc = crate::cdvd::call_cd_get_disk_type(c)? == 0x12;
    if !data_disc {
        data_disc = crate::cdvd::call_cd_get_disk_type(c)? == 0x14;
    }
    if !data_disc {
        return Ok(0);
    }
    crate::cdvd::call_cd_disk_ready(c, 0)?;
    // The TOC (0x1000 bytes), lent where the old frame had it (offset 0x50 of 0x1210 bytes).
    lend(c, 0x11c0, crate::cdvd::call_cd_get_toc)?;
    // The read mode (0, 1, 0) and the first sector to read (the primary volume descriptor).
    ww(c, CD_LBA, 0x10);
    c.sb(CD_MODE + 1, 1);
    c.sb(CD_MODE, 0);
    c.sb(CD_MODE + 2, 0);
    let table_size = n.wrapping_mul(0x108);
    let malloc = rw(c, OPT_MALLOC);
    let entries = gcall(c, malloc, [STR_NAMED_DIR, table_size, 0])?;
    ww(c, DIR_ENTRIES, entries);
    crate::ea_mem_zero::call_mem_zero(c, entries, table_size)?;
    let builtin = rw(c, OPT_BUILTIN);
    if builtin != 0 {
        // A path and a file name (0x100 and 0xc0 bytes), lent where the old frame had them
        // (offsets 0x1050 and 0x1150 of 0x1210 bytes).
        lend(c, 0x1c0, |c, path| {
            read_builtin_files(c, builtin, path, path + 0x100)
        })?;
    } else {
        read_disc_files(c)?;
    }
    let count = rw(c, DIR_COUNT);
    if n < count {
        let free = rw(c, OPT_FREE);
        let entries = rw(c, DIR_ENTRIES);
        gcall(c, free, [entries])?;
        ww(c, DIR_ENTRIES, 0);
        ww(c, DIR_COUNT, 0);
        return Ok(0);
    }
    ww(c, CD_FILES, files);
    ww(c, CD_COUNT, count);
    let entries = rw(c, DIR_ENTRIES);
    let seed = rw(c, DIR_SEED);
    let sorted = call_adapt_cd_build_hash_table(c, entries, files, count, seed)?;
    ww(c, CD_SORTED, sorted);
    let free = rw(c, OPT_FREE);
    let entries = rw(c, DIR_ENTRIES);
    gcall(c, free, [entries])?;
    ww(c, DIR_COUNT, 0);
    ww(c, DIR_ENTRIES, 0);
    // (the semaphore, the read thread and their ids: gone)
    crate::cdvd::call_init_ee_cb(c)?;
    crate::cdvd::call_cd_callback(c, EA_FILE_CD_SIGNAL)?;
    ww(c, CD_SECTOR, SECTOR_BUFFER);
    crate::ealib::call_adapt_timer_add_callback(c, EA_FILE_CD_REMOUNT, 0, 0)?;
    Ok(rw(c, CD_COUNT))
}

/// The built-in file list (`{name, lba, size, path}`, 0x10 bytes each, ended by an empty name)
/// copied into the directory table: `path` without its first seven characters, `\` as `/`, then
/// the name without its last two characters (the `;1` of an ISO name).
fn read_builtin_files(c: &mut Cpu, list: u32, path: u32, name: u32) -> Result<(), Unwound> {
    let mut file = list;
    let first_name = rw(c, file);
    if c.lb(first_name) == 0 {
        return Ok(());
    }
    let mut entry = rw(c, DIR_ENTRIES);
    loop {
        let src = rw(c, file + 0xc).wrapping_add(7);
        ssx3_game_libc::mem::call_strcpy(c, path, src)?;
        if c.lb(path) != 0 {
            let mut p = path;
            loop {
                if c.lb(p) == 0x5c {
                    c.sb(p, 0x2f);
                }
                p = p.wrapping_add(1);
                if c.lb(p) == 0 {
                    break;
                }
            }
        }
        let file_name = rw(c, file);
        ssx3_game_libc::mem::call_strcpy(c, name, file_name)?;
        let len = ssx3_game_lib::memory::call_strlen_a(c, file_name)?;
        c.sb(len.wrapping_add(name).wrapping_sub(2), 0);
        crate::string::call_strcat(c, path, name)?;
        ssx3_game_libc::mem::call_strcpy(c, entry, path)?;
        let lba = rw(c, file + 4);
        let size = rw(c, file + 8);
        let count = rw(c, DIR_COUNT);
        ww(c, entry + 0x100, lba);
        ww(c, entry + 0x104, size);
        ww(c, DIR_COUNT, count.wrapping_add(1));
        file = file.wrapping_add(0x10);
        entry = entry.wrapping_add(0x108);
        let next = rw(c, file);
        if c.lb(next) == 0 {
            return Ok(());
        }
    }
}

/// Read the disc's directory tree: the primary volume descriptor's root record, or the record of
/// the configured root directory.
fn read_disc_files(c: &mut Cpu) -> Result<(), Unwound> {
    let pvd = call_adapt_cd_reset(c)?;
    c.sb(DIR_PATH + 1, 0);
    c.sb(DIR_PATH, 0x2f);
    let root = rw(c, SET_ROOT);
    if c.lb(root) == 0 {
        // The root record of the volume descriptor: sector at +0x9e, size at +0xa6.
        let lba = ulw(c, pvd.wrapping_add(0x9e));
        let size = ulw(c, pvd.wrapping_add(0xa6));
        call_adapt_cd_scan_dir(c, lba, size.wrapping_add(0x7ff) >> 11)?;
        return Ok(());
    }
    let lba = ulw(c, pvd.wrapping_add(0x9e));
    ww(c, CD_LBA, lba);
    let mut record = call_adapt_cd_reset(c)?;
    let end = SECTOR_BUFFER + 0x800;
    if end < record {
        return Ok(());
    }
    loop {
        // A directory record: length +0, sector +2, size +10, name length +0x20, name +0x21.
        let name_len = c.lb(record.wrapping_add(0x20)) as u32;
        let found = gcall(c, STRNCMP, [record.wrapping_add(0x21), root, name_len])? == 0;
        if found {
            crate::string::call_strcat(c, DIR_PATH, root)?;
            crate::string::call_strcat(c, DIR_PATH, STR_SLASH)?;
            let lba = ulw(c, record.wrapping_add(2));
            let size = ulw(c, record.wrapping_add(0xa));
            call_adapt_cd_scan_dir(c, lba, size.wrapping_add(0x7ff) >> 11)?;
            return Ok(());
        }
        let len = c.lb(record) as i8 as i32 as u32;
        record = record.wrapping_add(len);
        if end < record {
            return Ok(());
        }
    }
}

// ---------------------------------------------------------------------------
// EAFile_CdSignal (0x3e3ad8) and EAFile_AlarmHandler (0x3e3588).

/// `void EAFile_CdSignal(arg)`: the CD callback signalled the read thread's semaphore. Nothing
/// waits for it any more.
pub fn ea_file_cd_signal(_c: &mut Cpu) {}

/// `void EAFile_AlarmHandler(arg)`: acknowledged the delay alarm's semaphore and enabled
/// interrupts. The delays are native now; only the enable is left.
pub fn ea_file_alarm_handler(c: &mut Cpu) {
    c.ei();
}

// ---------------------------------------------------------------------------
// EAFile_CdRead (0x3e4648).

/// Plan the next step of a read of `bytes` bytes to `buf`, starting at a sector boundary: less
/// than a sector goes through the sector buffer, a 64-byte aligned destination reads whole
/// sectors straight in, else one sector through the buffer.
fn plan_step(c: &mut Cpu, buf: u32, bytes: i32) {
    let flags = rw(c, CD_FLAGS);
    if bytes < 2048 {
        ww(c, R_NSECT, 1);
        ww(c, CD_FLAGS, flags | 1);
        ww(c, R_STEP, bytes as u32);
    } else if buf & 0x3f == 0 {
        let step = bytes & !0x7ff;
        ww(c, CD_FLAGS, flags & !1);
        ww(c, R_NSECT, (step >> 11) as u32);
        ww(c, R_STEP, step as u32);
    } else {
        ww(c, R_NSECT, 1);
        ww(c, R_STEP, 0x800);
        ww(c, CD_FLAGS, flags | 1);
    }
}

/// `int EAFile_CdRead(int file, void *buf, int offset, int count)`: start reading `count` bytes
/// at `offset` of the disc file `file` (1-based) to `buf`; returns the bytes it will read
/// (clamped to the file's end). The first step is planned here; when its sector is the one in
/// the sector buffer the bytes are copied now and, with nothing left, the request completes.
pub fn ea_file_cd_read(
    c: &mut Cpu,
    file: u32,
    buf: u32,
    offset: i32,
    count: i32,
) -> Result<i32, Unwound> {
    let entry_size = rw(c, SET_NAMELEN).wrapping_add(0xc);
    let table = rw(c, CD_FILES);
    let entry = table.wrapping_add(file.wrapping_sub(1).wrapping_mul(entry_size));
    let rounded = if offset >= 0 {
        offset
    } else {
        offset.wrapping_add(0x7ff)
    };
    let part = offset.wrapping_sub((rounded >> 11) << 11);
    let file_lba = rw(c, entry + 4);
    let remaining = (rw(c, entry + 8) as i32).wrapping_sub(offset);
    let total = remaining.min(count);
    ww(c, R_PART, part as u32);
    ww(c, R_BUF, buf);
    if part == 0 {
        plan_step(c, buf, total);
    } else {
        // An unaligned start: one sector through the buffer, up to its end.
        let flags = rw(c, CD_FLAGS);
        ww(c, R_NSECT, 1);
        ww(c, CD_FLAGS, flags | 1);
        let step = if part.wrapping_add(total) < 2049 {
            total
        } else {
            0x800i32.wrapping_sub(part)
        };
        ww(c, R_STEP, step as u32);
    }
    let step = rw(c, R_STEP) as i32;
    ww(c, R_REST, total.wrapping_sub(step) as u32);
    let lba = file_lba.wrapping_add((rounded >> 11) as u32);
    ww(c, R_LBA, lba);
    if lba == rw(c, CD_CACHED) && step < 2049 {
        // The sector is in the buffer: copy this step now.
        let sector = rw(c, CD_SECTOR);
        let part = rw(c, R_PART);
        let dst = rw(c, R_BUF);
        ssx3_game_libc::mem::call_ea_mem_copy(c, dst, sector.wrapping_add(part), step as u32)?;
        let rest = rw(c, R_REST) as i32;
        if rest <= 0 {
            let flags = rw(c, CD_FLAGS);
            ww(c, CD_FLAGS, flags & !2);
            call_adapt_complete_request(c, 1)?;
            return Ok(total);
        }
        // More to read: the next sector, from its start.
        let next_buf = rw(c, R_BUF).wrapping_add(rw(c, R_STEP));
        let next_lba = rw(c, R_LBA).wrapping_add(1);
        ww(c, R_PART, 0);
        ww(c, R_LBA, next_lba);
        ww(c, R_BUF, next_buf);
        plan_step(c, next_buf, rest);
        let left = rw(c, R_REST).wrapping_sub(rw(c, R_STEP));
        ww(c, R_REST, left);
    }
    // The read is on its way (the reader signalled its semaphore here).
    let flags = rw(c, CD_FLAGS);
    ww(c, CD_RETRIES, 3);
    ww(c, CD_FLAGS, flags | 0xa);
    Ok(total)
}

// ---------------------------------------------------------------------------
// EAFile_CdMountDisc (0x3e3d78).

/// `int EAFile_CdMountDisc(void)` (`CDVD_recoverRead`): after a failed read, reopen the drive and
/// read the rest of the request again, sector by sector, with longer delays on every round
/// until a read gives no error; then restore the CD callback. Returns 0.
pub fn ea_file_cd_mount_disc(c: &mut Cpu) -> Result<u32, Unwound> {
    crate::cdvd::call_cd_callback(c, 0)?;
    // A copy of the read in progress (0x18 bytes, lent at the bottom of the old 0xd0-byte frame,
    // where the fixtures fill it), read back at once.
    let (mut lba, mut nsect, mut buf) = lend(c, 0xd0, |c, copy| -> Result<_, Unwound> {
        ssx3_game_libc::mem::call_ea_mem_copy(c, copy, CD_READ, 0x18)?;
        Ok((
            rw(c, copy + 0xc),
            rw(c, copy + 0x10) as i32,
            rw(c, copy + 0x14),
        ))
    })?;
    // The wait grows by 480 hsyncs every round.
    let mut wait = 0u32;
    loop {
        wait = wait.wrapping_add(0x1e0);
        while crate::cdvd::call_cd_init(c, 0)? == 0 {
            loop {
                delay(c, 0x1c20)?;
                if crate::cdvd::call_cd_init(c, 5)? != 0 {
                    break;
                }
            }
        }
        let mmode = rw(c, SET_MMODE);
        crate::cdvd::call_cd_mmode(c, mmode)?;
        delay(c, wait)?;
        loop {
            let sector = rw(c, CD_SECTOR);
            if crate::cdvd::call_cd_read(c, 0x10, 1, sector, CD_MODE)? != 0 {
                break;
            }
            delay(c, wait)?;
        }
        loop {
            let busy = crate::cdvd::call_cd_sync(c, 1)?;
            delay(c, wait)?;
            if busy == 0 {
                break;
            }
        }
        if crate::cdvd::call_cd_get_error(c)? == 0 && nsect > 0 {
            loop {
                crate::cdvd::call_cd_disk_ready(c, 0)?;
                loop {
                    let dst = if rw(c, CD_FLAGS) & 1 != 0 {
                        rw(c, CD_SECTOR)
                    } else {
                        buf
                    };
                    if crate::cdvd::call_cd_read(c, lba, 1, dst, CD_MODE)? != 0 {
                        break;
                    }
                    delay(c, wait)?;
                }
                loop {
                    let busy = crate::cdvd::call_cd_sync(c, 1)?;
                    delay(c, wait)?;
                    if busy == 0 {
                        break;
                    }
                }
                if crate::cdvd::call_cd_get_error(c)? != 0 {
                    delay(c, 0x1c20)?;
                    break;
                }
                lba = lba.wrapping_add(1);
                nsect -= 1;
                buf = buf.wrapping_add(0x800);
                if nsect <= 0 {
                    break;
                }
            }
        }
        if crate::cdvd::call_cd_get_error(c)? == 0 {
            break;
        }
    }
    crate::cdvd::call_init_ee_cb(c)?;
    crate::cdvd::call_cd_callback(c, EA_FILE_CD_SIGNAL)?;
    // (the reader's semaphore was signalled here)
    Ok(0)
}

// ---------------------------------------------------------------------------
// EAFile_CdShutdown (0x3e44b0).

/// `void EAFile_CdShutdown(void)`: remove the remount sync task and the CD callback, shut the CD
/// down. (The read thread and its semaphore are not there to delete.)
pub fn ea_file_cd_shutdown(c: &mut Cpu) -> Result<(), Unwound> {
    crate::ealib::call_adapt_timer_remove_callback(c, EA_FILE_CD_REMOUNT)?;
    crate::cdvd::call_cd_callback(c, 0)?;
    crate::cdvd::call_cd_init(c, 5)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// EAFile_CdIssueRead (0x3e3b00).

/// `int EAFile_CdIssueRead(void)` (`CDVD_issueStepRead`): issue the read of the current step (into
/// the sector buffer when flag bit 0 is set, else straight to the destination): up to three
/// `sceCdRead` tries with a growing delay and a sync between them. A try that is accepted sets
/// flag bit 1 (reading); three refusals set bits 1 and 2 (failed, for the remount).
pub fn ea_file_cd_issue_read(c: &mut Cpu) -> Result<(), Unwound> {
    let dst = if rw(c, CD_FLAGS) & 1 != 0 {
        rw(c, CD_SECTOR)
    } else {
        rw(c, R_BUF)
    };
    let mut tries = 0u32;
    let mut issued = false;
    while tries < 3 {
        let lba = rw(c, R_LBA);
        let nsect = rw(c, R_NSECT);
        if crate::cdvd::call_cd_read(c, lba, nsect, dst, CD_MODE)? != 0 {
            let flags = rw(c, CD_FLAGS);
            ww(c, CD_FLAGS, flags | 2);
            issued = true;
            break;
        }
        tries += 1;
        delay(c, tries)?;
        crate::cdvd::call_cd_sync(c, 0)?;
    }
    if !issued {
        let flags = rw(c, CD_FLAGS);
        ww(c, CD_FLAGS, flags | 6);
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// EAMutex_Init / EAMutex_Destroy (0x3e5698, 0x3e56e0).

/// `int EAMutex_Init(EAMutex *m)` (`MUTEX_create`): no owner, depth 0. The semaphore is gone (the
/// id word at `+0xc` is no longer written); a mutex is its owner and depth words.
pub fn ea_mutex_init(c: &mut Cpu, m: u32) -> u32 {
    ww(c, m + 8, 0);
    ww(c, m + 4, 0);
    0
}

/// `void EAMutex_Destroy(EAMutex *m)`: nothing to delete.
pub fn ea_mutex_destroy(_c: &mut Cpu, _m: u32) {}

// ---------------------------------------------------------------------------
// EAThread_* (0x3e5018 ..).

/// `void EAThread_InitMain()` (`THREAD_init`): record the main thread (signature, id 1: the main
/// job) and create the library mutex. The priority change is gone.
pub fn ea_thread_init_main(c: &mut Cpu) -> Result<(), Unwound> {
    ww(c, MAIN_THREAD, THREAD_SIGNATURE);
    ww(c, MAIN_THREAD + 4, 1);
    call_adapt_mutex_init(c, LIBRARY_MUTEX)?;
    Ok(())
}

/// `void EAThread_Shutdown()` (`THREAD_restore`): destroy the library mutex, clear the main
/// thread record.
pub fn ea_thread_shutdown(c: &mut Cpu) -> Result<(), Unwound> {
    call_adapt_mutex_destroy(c, LIBRARY_MUTEX)?;
    crate::ea_mem_zero::call_mem_zero(c, MAIN_THREAD, 8)?;
    Ok(())
}

/// `u32 EAThread_Create(thread, entry, start, stack, size, priority)` (`THREAD_createparam`):
/// start `entry(start)` as a job on `stack` (the priority code, 0x61-0x67 or 100, no longer
/// matters); the record gets the job's id at `+4` and the signature at `+0`. Returns 1, or 0 when
/// the job could not be started.
pub fn ea_thread_create(
    c: &mut Cpu,
    thread: u32,
    entry: u32,
    start: u32,
    stack: u32,
    size: u32,
    _priority: u32,
) -> u32 {
    let sp = stack.wrapping_add(size).wrapping_sub(0x2a0);
    let id = (c.hooks.start_job)(c, entry, start, GAME_GP, sp);
    ww(c, thread + 4, id as u32);
    if id == 0 {
        return 0;
    }
    ww(c, thread, THREAD_SIGNATURE);
    1
}

/// The thread argument of `EAThread_Destroy`: `-1` (the whole register) is the calling thread,
/// anything else a thread record (its job id at `+4`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ThreadRef {
    Caller,
    Record(u32),
}

impl ThreadRef {
    /// The argument register as the old body compared it (all 64 bits against `-1`).
    pub fn from_reg(a0: u64) -> ThreadRef {
        if a0 == u64::MAX {
            ThreadRef::Caller
        } else {
            ThreadRef::Record(a0 as u32)
        }
    }
}

/// What ending a job did (`EAThread_Destroy`, `EAThread_Exit`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ended {
    /// The job was not running (finished, ended before, never started): nothing to end.
    NotRunning,
    /// Another job was ended: it is not polled again.
    Other(i32),
    /// The calling job was ended: it stops when its poll returns, and its code must not run on.
    Caller(i32),
}

impl Ended {
    /// The old body's `v0`: `DeleteThread`'s answer (the thread id) for a thread it deleted, the
    /// status test's 0 otherwise.
    pub fn result(self) -> u32 {
        match self {
            Ended::NotRunning => 0,
            Ended::Other(id) | Ended::Caller(id) => id as u32,
        }
    }
}

/// End job `id` (`Hooks::end_job`); `caller` is the calling job's id.
fn end_job(c: &mut Cpu, id: i32, caller: i32) -> Ended {
    if !(c.hooks.end_job)(c, id) {
        Ended::NotRunning
    } else if id == caller {
        Ended::Caller(id)
    } else {
        Ended::Other(id)
    }
}

/// `void EAThread_Destroy(thread)` (`THREAD_destroy`): end the thread's job (the calling job for
/// `-1`), whether it ran, waited or was dormant; the kernel's status, terminate and delete calls
/// (and their interrupt-context forms) are one `Hooks::end_job`. A job that is not running is
/// left alone.
pub fn ea_thread_destroy(c: &mut Cpu, thread: ThreadRef) -> Ended {
    let caller = (c.hooks.thread_id)(c) as i32;
    let id = match thread {
        ThreadRef::Caller => caller,
        ThreadRef::Record(t) => rw(c, t.wrapping_add(4)) as i32,
    };
    end_job(c, id, caller)
}

/// How `EAThread_WaitForExit` found the thread.
fn thread_exited(c: &mut Cpu, id: i32) -> Option<u32> {
    if id == 0 {
        // A record whose job never started: no thread (status 0), not dormant.
        Some(0)
    } else if !(c.hooks.job_alive)(c, id) {
        // Finished or ended: dormant (status 0x10).
        Some(1)
    } else {
        None
    }
}

/// `u32 EAThread_WaitForExit(thread, timeout)` (`THREAD_waitexit`): wait for the record's job to
/// end, polling `Hooks::job_alive`. 1 when it ended (dormant), 0 for a record whose job never
/// started or when the wait gives up. `timeout` (ticks of `EATimer_GetTicks`) 0 waits for ever;
/// otherwise the old loop went on only while its deadline (start + `timeout`, signed 32-bit) was
/// already past, so before the deadline it gives up after one round, as here.
///
/// The old yield between polls (`THREAD_yieldticks(0)`) let the other threads run. A register-
/// level caller cannot give the machine to another job, so each round lets time pass to the next
/// event instead (what an interrupt handler does, `EAThread_Destroy` included, still happens);
/// after about a second of rounds the wait halts with a message. Typed job code awaits
/// [`ea_thread_wait_for_exit_job`], which lets the other jobs run between polls.
pub fn ea_thread_wait_for_exit(c: &mut Cpu, thread: u32, timeout: u32) -> Result<u32, Unwound> {
    let deadline = crate::ea_stream_file::call_get_ticks(c)?.wrapping_add(timeout) as i32;
    let id = rw(c, thread.wrapping_add(4)) as i32;
    let mut rounds = 0;
    loop {
        if let Some(r) = thread_exited(c, id) {
            return Ok(r);
        }
        if !wait_round(
            c,
            &mut rounds,
            WAIT_FOR_EXIT_HEAD,
            "EAThread_WaitForExit: the thread does not end (a register-level wait cannot run other jobs)",
        ) {
            return Err(Unwound);
        }
        if timeout != 0 && deadline >= crate::ea_stream_file::call_get_ticks(c)? as i32 {
            return Ok(0);
        }
    }
}

/// [`ea_thread_wait_for_exit`] for typed job code: between polls the job yields, so the other
/// jobs run (the thread waited for among them) and time passes as the frame driver moves it. No
/// bound with `timeout` 0: the old wait had none, and the frame goes on around it.
pub async fn ea_thread_wait_for_exit_job(
    cx: &mut Ctx,
    thread: u32,
    timeout: u32,
) -> Result<u32, Unwound> {
    let c = cx.cpu();
    let deadline = crate::ea_stream_file::call_get_ticks(c)?.wrapping_add(timeout) as i32;
    let id = rw(c, thread.wrapping_add(4)) as i32;
    loop {
        if let Some(r) = thread_exited(cx.cpu(), id) {
            return Ok(r);
        }
        cx.yield_now().await;
        if timeout != 0 && deadline >= gcall(cx.cpu(), EA_TIMER_GET_TICKS, [])? as i32 {
            return Ok(0);
        }
    }
}

/// `void EAThread_Exit()` (`THREAD_exit`, `ExitDeleteThread`): end the calling job. `None` when
/// the caller is no running job (an interrupt handler, the host): that halts.
pub fn ea_thread_exit(c: &mut Cpu) -> Option<i32> {
    let caller = (c.hooks.thread_id)(c) as i32;
    match end_job(c, caller, caller) {
        Ended::Caller(id) => Some(id),
        _ => {
            halt(c, "EAThread_Exit: the caller is not a running job");
            None
        }
    }
}

/// The calling job was ended: its register-level code unwinds from `entry` (every caller sees
/// `pc` away from its return address and returns at once; the job ends at its poll's end).
fn unwind_ended(c: &mut Cpu, entry: u32) {
    c.pc = entry | UNWIND;
}

/// `void EAThread_WakeupAlarm(arg)` (`THREAD_wakeOnAlarm`): the delay alarm's handler woke the
/// sleeping thread. The delays are native; nothing sleeps on an alarm.
pub fn ea_thread_wakeup_alarm(_c: &mut Cpu) {}

/// `void THREAD_yieldticks(int ticks)`: sleep `ticks` timer ticks: a delay of `ticks * hblank
/// rate / tick rate` hsyncs (16 bits), the way `EAFile_DelayTicks` waits. With `ticks <= 0` it
/// rotated the thread's ready queue: a place where due events are delivered.
pub fn thread_yieldticks(c: &mut Cpu, ticks: i32) -> Result<(), Unwound> {
    if ticks > 0 {
        let tick_rate = crate::ealib::call_adapt_timer_get_tick_rate(c)? as i32;
        let hblank_rate = rw(c, TIMER_HBLANK_RATE) as i32;
        let hsyncs = (mips_div(ticks.wrapping_mul(hblank_rate), tick_rate) as u32) & 0xffff;
        delay(c, hsyncs)?;
    } else {
        deliver_events(c);
    }
    Ok(())
}

/// `void EAThread_Yield(int ms)`: sleep `ms` milliseconds (`ms * tick rate / 1000` ticks, at least
/// one) with `THREAD_yieldticks`; with `ms == 0` just a place where due events are delivered.
pub fn ea_thread_yield(c: &mut Cpu, ms: i32) -> Result<(), Unwound> {
    if ms != 0 {
        let rate = rw(c, TIMER_TICK_RATE) as i32;
        let ticks = mips_div(ms.wrapping_mul(rate), 1000);
        let ticks = if ticks > 0 { ticks } else { 1 };
        call_adapt_yieldticks(c, ticks as u32)?;
    } else {
        deliver_events(c);
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// EATimer_Init (0x3e4af0).

/// One H-blank of the machine, which is NTSC: 15734 a second (what timer 0 counted in its
/// H-blank mode, `ssx3_ps2::hw`'s clock select 3).
const NTSC_HBLANK: Time = Time::from_hz(15_734);

/// The library tick's period: `compare` counts of timer 1 at its clock, the bus clock over
/// `prescale`. The handler restarted the count at 0 with the compare moved on by the compare
/// value, so one interrupt came every `compare` counts; a compare value of 0 is met only when
/// the 16-bit count wraps, after 0x10000 counts.
fn tick_period(prescale: u64, compare: u16) -> Time {
    let counts = if compare == 0 {
        0x1_0000
    } else {
        compare as u64
    };
    Time::from_bus_cycles(prescale).times(counts)
}

/// What the calibration counted on timer 0: the H-blanks of `waited` tick periods (from the
/// start of timer 1 to the last interrupt waited for), as the 16-bit difference of two counts.
fn measured_hblanks(waited: u64, period: Time) -> u32 {
    ((period.times(waited).cycles() / NTSC_HBLANK.cycles()) & 0xffff) as u32
}

/// The video mode `EATimer_SetVideoMode` is given for a measured H-blank count: 1 (NTSC,
/// 15701-15799), 2 (PAL, 15576-15674), 3 (28801-31999), or none.
fn video_mode(hblanks: u32) -> Option<u32> {
    if hblanks.wrapping_sub(15701) < 0x63 {
        Some(1)
    } else if hblanks.wrapping_sub(15576) < 0x63 {
        Some(2)
    } else if hblanks.wrapping_sub(28801) < 0xc7f {
        Some(3)
    } else {
        None
    }
}

/// `int EATimer_Init(int hz)` (`TIMER_init`): start the library tick at `hz` (0 means 100). The
/// compare value and the clock come from the rate as timer 1 was programmed (bus clock / 1 from
/// 3150 Hz, / 16 from 196 Hz, / 256 below); the machine calls `EATimer_Rcnt1Handler` every
/// compare period (`Hooks::tick_timer`), in place of timer 1's compare
/// interrupt on INTC 10. Unless the video mode is known it is set from the H-blanks the machine
/// (NTSC) has in the ticks-per-interrupt periods the old calibration waited on timer 0 for
/// (`EATimer_SetVideoMode(1)` at the rates the game asks for); no wait, no timer register. The
/// shutdown handler is registered last. Returns the ticks per interrupt. A second call returns
/// it at once.
pub fn eatimer_init(c: &mut Cpu, hz: i32) -> Result<u32, Unwound> {
    if rw(c, TIMER_HANDLER_ID) != 0 {
        return Ok(rw(c, TIMER_TICK_RATE));
    }
    let hz = if hz == 0 { 100 } else { hz };
    // Counts per second and prescaler by rate: >= 3150 Hz /1, >= 196 Hz /16, below /256.
    let (base, prescale): (i32, u64) = if hz >= 3150 {
        (0x08ca_0000, 1)
    } else if hz >= 196 {
        (0x008c_a000, 16)
    } else {
        (0x0008_ca00, 256)
    };
    let half = hz.wrapping_add(((hz as u32) >> 31) as i32) >> 1;
    let compare = mips_div(half.wrapping_add(base), hz) as u16;
    c.sh(TIMER_COMPARE, compare as u64);
    let ticks = mips_div(base, compare as i32);
    ww(c, TIMER_TICK_RATE, ticks as u32);
    let period = tick_period(prescale, compare);
    (c.hooks.tick_timer)(
        c,
        Some(TickTimer {
            period,
            entry: EA_TIMER_RCNT1_HANDLER,
        }),
    );
    ww(c, TIMER_HANDLER_ID, TIMER_INSTALLED);
    if rw(c, TIMER_HBLANK_RATE) == 0 {
        // The old wait: until the interrupt count reaches its value plus the tick rate.
        let start = rw(c, TIMER_IRQ_COUNT) as i32;
        let end = start.wrapping_add(rw(c, TIMER_TICK_RATE) as i32);
        let waited = if start < end {
            end.wrapping_sub(start) as u32 as u64
        } else {
            0
        };
        if let Some(mode) = video_mode(measured_hblanks(waited, period)) {
            crate::ealib::call_adapt_timer_set_video_mode(c, mode)?;
        }
    }
    gcall(c, EA_ADD_SHUTDOWN_HANDLER, [EA_TIMER_SHUTDOWN])?;
    Ok(rw(c, TIMER_TICK_RATE))
}

// ---------------------------------------------------------------------------
// EAThread_IsCurrent / GetPriority / SetPriority / IsFinished, EAFile_CdReadThread (cluster n2).

/// The priorities `EAThread_SetPriority` was given, by job id: the kernel's priority is gone and
/// nothing schedules by it, so this is only what `EAThread_GetPriority` reports back.
#[derive(Default)]
pub struct ThreadPriorities {
    by_id: std::collections::HashMap<u32, u32>,
}

/// The id a thread argument stands for: null is the library's current id word, `-1` the calling
/// job, else the id in the record (`+4`).
fn thread_id_of(c: &mut Cpu, thread: u32) -> u32 {
    match thread {
        0 => rw(c, CURRENT_THREAD_ID),
        THREAD_SELF => (c.hooks.thread_id)(c),
        t => rw(c, t.wrapping_add(4)),
    }
}

/// `u32 EAThread_IsCurrent(thread)` (0x3e5440): nonzero when the caller runs on `thread` (null
/// means the library's current id, `-1` the caller itself).
pub fn ea_thread_is_current(c: &mut Cpu, thread: u32) -> u32 {
    let me = (c.hooks.thread_id)(c);
    (me == thread_id_of(c, thread)) as u32
}

/// `u32 EAThread_GetPriority(thread)` (0x3e5498): the priority last set for the thread (0 when
/// none was: the kernel's priority word is gone).
pub fn ea_thread_get_priority(c: &mut Cpu, thread: u32) -> u32 {
    let id = thread_id_of(c, thread);
    c.state::<ThreadPriorities>()
        .by_id
        .get(&id)
        .copied()
        .unwrap_or(0)
}

/// `u32 EAThread_SetPriority(thread, prio)` (0x3e5508): remember the priority (no scheduler to
/// tell); always 1.
pub fn ea_thread_set_priority(c: &mut Cpu, thread: u32, prio: u32) -> u32 {
    let id = thread_id_of(c, thread);
    c.state::<ThreadPriorities>().by_id.insert(id, prio);
    1
}

/// `u32 EAThread_IsFinished(thread)` (0x3e5580): the record's job id is 0 when the job never
/// started (finished); a job that exists runs or waits (not finished). A job that returned is
/// not noticed: nothing asks for it in a normal run.
pub fn ea_thread_is_finished(c: &mut Cpu, thread: u32) -> u32 {
    (rw(c, thread.wrapping_add(4)) == 0) as u32
}

/// `void EAFile_CdReadThread()`: the CD read thread's body. It is not started any more (the
/// semaphore it waited on is gone), so reaching it halts.
pub fn ea_file_cd_read_thread(c: &mut Cpu) {
    halt(
        c,
        "EAFile_CdReadThread: never started (the CD reads are native)",
    );
}

// ---------------------------------------------------------------------------
// Register adapters (what the override table installs).

fn adapt_cd_init(c: &mut Cpu) {
    let (n, files) = (arg(c, 0), arg(c, 1));
    guest_ret(c, |c| ea_file_cd_init(c, n, files).map(Some));
}

fn adapt_cd_signal(c: &mut Cpu) {
    adapt(c, adapt_cd_signal_entry)
}

fn adapt_cd_signal_entry(c: &mut Cpu, _: &Args) -> Done {
    ea_file_cd_signal(c);
    Ok(Out::VOID)
}

fn adapt_cd_read(c: &mut Cpu) {
    let (file, buf, offset, count) = (arg(c, 0), arg(c, 1), arg(c, 2) as i32, arg(c, 3) as i32);
    guest_ret(c, |c| {
        ea_file_cd_read(c, file, buf, offset, count).map(|v| Some(v as u32))
    });
}

fn adapt_cd_mount_disc(c: &mut Cpu) {
    guest_ret(c, |c| ea_file_cd_mount_disc(c).map(Some));
}

fn adapt_cd_shutdown(c: &mut Cpu) {
    guest_ret(c, |c| ea_file_cd_shutdown(c).map(|_| None));
}

fn adapt_alarm_handler(c: &mut Cpu) {
    adapt(c, adapt_alarm_handler_entry)
}

fn adapt_alarm_handler_entry(c: &mut Cpu, _: &Args) -> Done {
    ea_file_alarm_handler(c);
    Ok(Out::VOID)
}

fn adapt_cd_issue_read(c: &mut Cpu) {
    guest_ret(c, |c| ea_file_cd_issue_read(c).map(|_| None));
}

fn adapt_mutex_init(c: &mut Cpu) {
    adapt(c, adapt_mutex_init_entry)
}

fn adapt_mutex_init_entry(c: &mut Cpu, a: &Args) -> Done {
    let m = a.w(0);
    Ok(Out::word(ea_mutex_init(c, m)))
}

fn adapt_mutex_destroy(c: &mut Cpu) {
    adapt(c, adapt_mutex_destroy_entry)
}

fn adapt_mutex_destroy_entry(c: &mut Cpu, a: &Args) -> Done {
    let m = a.w(0);
    ea_mutex_destroy(c, m);
    Ok(Out::VOID)
}

fn adapt_thread_init_main(c: &mut Cpu) {
    guest_ret(c, |c| ea_thread_init_main(c).map(|_| None));
}

fn adapt_thread_shutdown(c: &mut Cpu) {
    guest_ret(c, |c| ea_thread_shutdown(c).map(|_| None));
}

fn adapt_thread_create(c: &mut Cpu) {
    adapt(c, adapt_thread_create_entry)
}

fn adapt_thread_create_entry(c: &mut Cpu, args: &Args) -> Done {
    let a: [u32; 6] = [
        args.w(0),
        args.w(1),
        args.w(2),
        args.w(3),
        args.w(4),
        args.w(5),
    ];
    Ok(Out::word(ea_thread_create(
        c, a[0], a[1], a[2], a[3], a[4], a[5],
    )))
}

/// Ending the caller's own job unwinds instead of returning.
fn adapt_thread_destroy(c: &mut Cpu) {
    let thread = ThreadRef::from_reg(crate::abi::arg64(c, 0));
    let ended = ea_thread_destroy(c, thread);
    set_ret(c, ended.result());
    match ended {
        Ended::Caller(_) => unwind_ended(c, EA_THREAD_DESTROY),
        _ => ret(c),
    }
}

fn adapt_yieldticks(c: &mut Cpu) {
    let ticks = arg(c, 0) as i32;
    guest_ret(c, |c| thread_yieldticks(c, ticks).map(|_| None));
}

fn adapt_wakeup_alarm(c: &mut Cpu) {
    adapt(c, adapt_wakeup_alarm_entry)
}

fn adapt_wakeup_alarm_entry(c: &mut Cpu, _: &Args) -> Done {
    ea_thread_wakeup_alarm(c);
    Ok(Out::VOID)
}

fn adapt_thread_yield(c: &mut Cpu) {
    let ms = arg(c, 0) as i32;
    guest_ret(c, |c| ea_thread_yield(c, ms).map(|_| None));
}

fn adapt_wait_for_exit(c: &mut Cpu) {
    let (thread, timeout) = (arg(c, 0), arg(c, 1));
    guest_ret(c, |c| ea_thread_wait_for_exit(c, thread, timeout).map(Some));
}

/// Unwinds the ended caller; a halt leaves the machine as `fatal` left it.
fn adapt_thread_exit(c: &mut Cpu) {
    if ea_thread_exit(c).is_some() {
        unwind_ended(c, EA_THREAD_EXIT);
    }
}

fn adapt_timer_init(c: &mut Cpu) {
    let hz = arg(c, 0) as i32;
    guest_ret(c, |c| eatimer_init(c, hz).map(Some));
}

fn adapt_thread_is_current(c: &mut Cpu) {
    adapt(c, adapt_thread_is_current_entry)
}

fn adapt_thread_is_current_entry(c: &mut Cpu, a: &Args) -> Done {
    let t = a.w(0);
    Ok(Out::word(ea_thread_is_current(c, t)))
}

fn adapt_thread_get_priority(c: &mut Cpu) {
    adapt(c, adapt_thread_get_priority_entry)
}

fn adapt_thread_get_priority_entry(c: &mut Cpu, a: &Args) -> Done {
    let t = a.w(0);
    Ok(Out::word(ea_thread_get_priority(c, t)))
}

fn adapt_thread_set_priority(c: &mut Cpu) {
    let (t, p) = (arg(c, 0), arg(c, 1));
    let v = ea_thread_set_priority(c, t, p);
    set_ret(c, v);
    ret(c);
}

fn adapt_thread_is_finished(c: &mut Cpu) {
    adapt(c, adapt_thread_is_finished_entry)
}

fn adapt_thread_is_finished_entry(c: &mut Cpu, a: &Args) -> Done {
    let t = a.w(0);
    Ok(Out::word(ea_thread_is_finished(c, t)))
}

/// Halts, leaving the machine as `fatal` left it.
fn adapt_cd_read_thread(c: &mut Cpu) {
    ea_file_cd_read_thread(c);
}

// ---------------------------------------------------------------------------
// The request layer (`FILESYS_*`, 0x3dcbd8 ..): the file system's command manager at `FS`, the
// request pool (0x30-byte `FILEOPERATION_def` slots), the handle pool (0x110-byte `HANDLE_def`
// records) and the queue. Their guest layout stays (register-level readers remain); the mutex
// is the owner/depth words behind `EAMutex_Lock`/`Unlock`, which are still called by address.

/// `gFileDevice` (`FILE_FILEDEVICE`, 0x519ab0): request slot count (0 = not started), handle
/// count, highest priority served, queued count, paused (wait level), mutex (0x10 bytes), the
/// request being served, the request slots, the handle slots, the queue head, the open big files.
const FS: u32 = 0x0051_9ab0;
const FS_MAXOPS: u32 = FS;
const FS_MAXOPEN: u32 = FS + 4;
const FS_MINPRIO: u32 = FS + 8;
const FS_QUEUED: u32 = FS + 0xc;
const FS_PAUSED: u32 = FS + 0x10;
const FS_MUTEX: u32 = FS + 0x14;
const FS_EXEC: u32 = FS + 0x24;
const FS_OPLIST: u32 = FS + 0x28;
const FS_HANDLES: u32 = FS + 0x2c;
const FS_QHEAD: u32 = FS + 0x30;
const FS_BIGLIST: u32 = FS + 0x34;
/// The block the layer's memory came from (`pFileDeviceMem`).
const FS_MEM: u32 = 0x0051_9ae8;
/// The next request serial (wraps from 0xfffff to 1).
const REQ_SERIAL: u32 = 0x0045_0c0c;
/// The allocator options: allocator (`gFileSysOpts.malloc`), free (`.free`).
const OPT_ALLOC: u32 = OPT_MALLOC;
/// The CD drive mode word (nonzero: the CD layer is used).
const SET_CD_ENABLED: u32 = SET_MMODE;

/// `FILEOPERATION_def`: handle word (id 20 bits, type 4 bits, slot index 8 bits), cancelled,
/// status, error, priority, user data, value, amount, data, file handle, callback, queue link.
const OP_ID: u32 = 0;
const OP_CANCELLED: u32 = 4;
const OP_STATUS: u32 = 8;
const OP_ERROR: u32 = 0xc;
const OP_PRIORITY: u32 = 0x10;
const OP_USERDATA: u32 = 0x14;
const OP_VALUE: u32 = 0x18;
const OP_AMOUNT: u32 = 0x1c;
const OP_DATA: u32 = 0x20;
const OP_HANDLE: u32 = 0x24;
const OP_NEXT: u32 = 0x2c;
const OP_SIZE: u32 = 0x30;
/// `HANDLE_def`: device file, length, offset inside the archive (0 = a plain file), start
/// sector, name.
const H_INFO: u32 = 0;
const H_LENGTH: u32 = 4;
const H_BIGOFFSET: u32 = 8;
const H_STARTSECTOR: u32 = 0xc;
const H_NAME: u32 = 0x10;
const H_SIZE: u32 = 0x110;
/// `FILEBIG_def`: header buffer, its size, memory flags, the open archive, the add operation,
/// the list link.
const BIG_HEADER: u32 = 0;
const BIG_HEADERSIZE: u32 = 4;
const BIG_MEMFLAGS: u32 = 8;
const BIG_HANDLE: u32 = 0xc;
const BIG_FOP: u32 = 0x10;
const BIG_NEXT: u32 = 0x14;
/// The operation types (bits 20-23 of the handle word).
const T_OPEN: u32 = 2;
const T_CLOSE: u32 = 3;
const T_READ: u32 = 4;
const T_WRITE: u32 = 5;
const T_SIZE: u32 = 6;
const T_NULL: u32 = 7;
const T_EXIST: u32 = 8;
const T_ADDBIG: u32 = 9;
const T_DELBIG: u32 = 10;
/// The operation errors.
const FERR_NO_HANDLES: u32 = 2;
const FERR_BIG_CLOSE: u32 = 3;
const FERR_BIG_OPEN: u32 = 4;
const FERR_INVALID_HANDLE: u32 = 6;
/// The size of an open-command's stack frame, and the name buffers in it: the archive name, the
/// entry name, then two result words (`BigFile_FindEntry`'s offset and size).
const SERVICE_FRAME: u32 = 0x270;
const FRAME_BIG_NAME: u32 = 0;
const FRAME_ENTRY_NAME: u32 = 0x100;
const FRAME_FOUND_OFFSET: u32 = 0x200;
const FRAME_FOUND_SIZE: u32 = 0x204;
/// A wait for a request that nothing completes ends here.
const WAIT_ROUNDS: u32 = 1 << 24;
/// The ctype table (indexed with a signed byte; bit 0 is "uppercase").
const CTYPE_TABLE: u32 = 0x0049_9c81;
/// The allocation tag of the layer's memory ("File Sys") and of an archive header buffer.
const STR_FILE_SYS: u32 = 0x0049_5d28;
const STR_BIGFILE_BUF: u32 = 0x0049_5d68;
/// `EAFile_OnBigHeaderRead` (0x3dd8e8): the callback of a header read.
const EA_FILE_ON_BIG_HEADER_READ: u32 = 0x003d_d8e8;

// Register-level callees of the layer.
#[cfg(test)]
const EA_FILE_ALLOC_FILE_HANDLE: u32 = 0x003d_e800;
#[cfg(test)]
const EA_FILE_RELEASE_REQUEST: u32 = 0x003d_d310;
const EA_FILE_QUEUE_READ: u32 = 0x003d_d648;
const EA_FILE_SET_REQUEST_CALLBACK: u32 = 0x003d_cf70;
const EA_FILE_PLATFORM_OPEN: u32 = 0x003e_3208;
#[cfg(test)]
const EA_FILE_PLATFORM_CLOSE: u32 = 0x003e_32f8;
#[cfg(test)]
const EA_FILE_PLATFORM_GET_SIZE: u32 = 0x003e_34e8;
const BIG_FILE_FIND_ENTRY: u32 = 0x003e_2768;
#[cfg(test)]
const BIG_FILE_GET_TYPE: u32 = 0x003e_2500;
const BIG_FILE_GET_HEADER_SIZE: u32 = 0x003e_2580;
#[cfg(test)]
const EA_THREAD_IS_CURRENT: u32 = 0x003e_5440;
#[cfg(test)]
const EA_THREAD_YIELD: u32 = 0x003e_5398;
#[cfg(test)]
const EA_TIMER_SERVICE_CALLBACKS: u32 = 0x003e_5928;
const STRCHR: u32 = 0x0041_6404;
const STRNCPY: u32 = 0x0041_6ce0;
const STRCMP: u32 = 0x0041_65a8;

/// The request slot of the handle word `op` (the slot index is its top byte).
fn op_slot(c: &mut Cpu, op: u32) -> u32 {
    rw(c, FS_OPLIST).wrapping_add((op >> 24).wrapping_mul(OP_SIZE))
}

/// `op` is a live handle: not 0 and its serial (bits 0-19) is the one of its slot.
fn op_valid(c: &mut Cpu, op: u32) -> bool {
    if op == 0 {
        return false;
    }
    let slot = op_slot(c, op);
    (rw(c, slot + OP_ID) ^ op) & 0x000f_ffff == 0
}

/// The operation type of the handle word `word`.
fn op_type(word: u32) -> u32 {
    (word >> 20) & 0xf
}

/// Make the request an operation of type `ty` (the type bits of its handle word).
fn set_type(c: &mut Cpu, req: u32, ty: u32) {
    let word = rw(c, req + OP_ID);
    ww(c, req + OP_ID, (word & 0xff0f_ffff) | (ty << 20));
}

/// `EAFile_QueueSignalStub` marks a request that cannot run.
fn fail_request(c: &mut Cpu, req: u32, error: u32) -> Result<(), Unwound> {
    ww(c, req + OP_ERROR, error);
    call_adapt_queue_signal_stub(c)?;
    Ok(())
}

/// A call with the fifth and sixth argument registers (`t0`, `t1`) set.
fn gcall6(c: &mut Cpu, addr: u32, a: [u32; 4], t0: u32, t1: u32) -> Result<u32, Unwound> {
    c.g[T0][0] = sx(t0);
    c.g[T1][0] = sx(t1);
    gcall(c, addr, a)
}

fn gcall_wide(c: &mut Cpu, addr: u32, args: impl AsRef<[u32]>) -> Result<u64, Unwound> {
    gcall(c, addr, args)?;
    Ok(c.g[V0][0])
}

// ---------------------------------------------------------------------------
// EAFile_ReleaseRequest (0x3dd310, `FILESYS_completeop`).

/// `int EAFile_ReleaseRequest(handle)`: the result of a finished request by its type (a handle,
/// the status, a value, the bytes moved; a write also grows the file's length), freeing the file
/// handle of a failed open first, then the request slot.
pub fn ea_file_release_request(c: &mut Cpu, req: u32) -> Result<u32, Unwound> {
    let slot = op_slot(c, req);
    let status = rw(c, slot + OP_STATUS) as i32;
    let mut result = 0;
    if status == 1 {
        result = match op_type(rw(c, slot + OP_ID)) {
            T_OPEN | T_ADDBIG => rw(c, slot + OP_HANDLE),
            T_CLOSE | T_NULL | T_DELBIG => rw(c, slot + OP_STATUS),
            T_READ => rw(c, slot + OP_AMOUNT),
            T_SIZE | T_EXIST => rw(c, slot + OP_VALUE),
            T_WRITE => {
                let handle = rw(c, slot + OP_HANDLE);
                let amount = rw(c, slot + OP_AMOUNT);
                let end = amount.wrapping_add(rw(c, slot + OP_VALUE));
                if (rw(c, handle + H_LENGTH) as i32) < end as i32 {
                    ww(c, handle + H_LENGTH, end);
                }
                amount
            }
            _ => 0,
        };
    } else if status == -1 || status == -2 {
        let ty = op_type(rw(c, slot + OP_ID));
        if ty == T_OPEN || ty == T_ADDBIG {
            let handle = rw(c, slot + OP_HANDLE);
            call_adapt_free_file_handle(c, handle)?;
        }
    }
    crate::ealib::call_adapt_file_free_request(c, slot)?;
    Ok(result)
}

// ---------------------------------------------------------------------------
// EAFile_StrICmp (0x3e2490, `BIG_stricmp`).

/// `int EAFile_StrICmp(a, b)`: the first difference of the two strings with the uppercase
/// letters (the ctype table's bit 0, indexed with the signed byte) lowered, else 0.
pub fn eafile_str_icmp(c: &mut Cpu, a: u32, b: u32) -> u32 {
    let lower = |c: &mut Cpu, ch: i32| -> i32 {
        let upper = c.lbu((ch as u32).wrapping_add(CTYPE_TABLE)) & 1 != 0;
        if upper { ch.wrapping_add(0x20) } else { ch }
    };
    let (mut a, mut b) = (a, b);
    loop {
        let ca = (c.lb(a) as i8) as i32;
        let cb = (c.lb(b) as i8) as i32;
        let diff = lower(c, ca).wrapping_sub(lower(c, cb));
        if diff != 0 || ca == 0 {
            return diff as u32;
        }
        a = a.wrapping_add(1);
        b = b.wrapping_add(1);
    }
}

// ---------------------------------------------------------------------------
// EAFile_QueueRead (0x3dd648, `FILESYS_read`).

/// `int EAFile_QueueRead(file, offset, buffer, size, priority, userdata)`: queue a read of
/// `size` bytes (cut at the file's length) and return the request's handle word. A null file
/// fails the request (error 6).
pub fn ea_file_queue_read(
    c: &mut Cpu,
    file: u32,
    offset: u32,
    buffer: u32,
    size: u32,
    priority: u32,
    userdata: u32,
) -> Result<u32, Unwound> {
    let req = call_adapt_alloc_request(c)?;
    ww(c, req + OP_USERDATA, userdata);
    ww(c, req + OP_PRIORITY, priority);
    set_type(c, req, T_READ);
    if file == 0 {
        fail_request(c, req, FERR_INVALID_HANDLE)?;
    }
    ww(c, req + OP_HANDLE, file);
    let length = rw(c, file + H_LENGTH) as i32;
    ww(c, req + OP_DATA, buffer);
    ww(c, req + OP_VALUE, offset);
    let mut bytes = size as i32;
    if length < (offset as i32).wrapping_add(bytes) {
        bytes = length.wrapping_sub(offset as i32);
    }
    ww(c, req + OP_AMOUNT, bytes as u32);
    call_adapt_service_queue(c, req)?;
    Ok(rw(c, req + OP_ID))
}

// ---------------------------------------------------------------------------
// EAFile_AllocRequest (0x3de670, `reserveop`).

/// `EAFileRequest *EAFile_AllocRequest(void)`: under the mutex, take the first free request
/// slot (state 0 in its handle word), mark it allocated (state 1), put its index in the top byte
/// and the next serial (1..0xfffff) in the low 20 bits. With every slot taken the compiled body
/// spun forever: this halts.
pub fn ea_file_alloc_request(c: &mut Cpu) -> Result<u32, Unwound> {
    crate::ea_mutex::call_lock(c, FS_MUTEX)?;
    let count = rw(c, FS_MAXOPS) as i32;
    let mut index = 0i32;
    if count > 0 {
        loop {
            let slot = rw(c, FS_OPLIST).wrapping_add((index as u32).wrapping_mul(OP_SIZE));
            let word = rw(c, slot + OP_ID);
            if op_type(word) == 0 {
                ww(c, slot + OP_ID, (word & 0xff0f_ffff) | 0x0010_0000);
                let slot = rw(c, FS_OPLIST).wrapping_add((index as u32).wrapping_mul(OP_SIZE));
                c.sb(slot + 3, index as u64);
                let serial = rw(c, REQ_SERIAL);
                let slot = rw(c, FS_OPLIST).wrapping_add((index as u32).wrapping_mul(OP_SIZE));
                let word = rw(c, slot + OP_ID);
                ww(
                    c,
                    slot + OP_ID,
                    (word & 0xfff0_0000) | (serial & 0x000f_ffff),
                );
                let next = serial.wrapping_add(1);
                ww(c, REQ_SERIAL, next);
                if 0x000f_ffff < next as i32 {
                    ww(c, REQ_SERIAL, 1);
                }
                break;
            }
            index += 1;
            if index >= rw(c, FS_MAXOPS) as i32 {
                break;
            }
        }
    }
    crate::ea_mutex::call_unlock(c, FS_MUTEX)?;
    if index == rw(c, FS_MAXOPS) as i32 {
        halt(c, "EAFile_AllocRequest: no free request slot");
        return Ok(0);
    }
    Ok(rw(c, FS_OPLIST).wrapping_add((index as u32).wrapping_mul(OP_SIZE)))
}

// ---------------------------------------------------------------------------
// EAFile_QueueOpen (0x3dd4e8, `FILESYS_open`).

/// `int EAFile_QueueOpen(name, flags, priority, userdata)`: queue an open of `name` (copied
/// into a new file handle) and return the request's handle word. Without a free file handle the
/// request fails (error 2).
pub fn ea_file_queue_open(
    c: &mut Cpu,
    name: u32,
    flags: u32,
    priority: u32,
    userdata: u32,
) -> Result<u32, Unwound> {
    let req = call_adapt_alloc_request(c)?;
    ww(c, req + OP_USERDATA, userdata);
    ww(c, req + OP_VALUE, flags);
    ww(c, req + OP_PRIORITY, priority);
    set_type(c, req, T_OPEN);
    let handle = call_adapt_alloc_file_handle(c)?;
    ww(c, req + OP_HANDLE, handle);
    if handle == 0 {
        fail_request(c, req, FERR_NO_HANDLES)?;
    }
    let dst = rw(c, req + OP_HANDLE).wrapping_add(H_NAME);
    gcall(c, STRNCPY, [dst, name, 0x100])?;
    call_adapt_service_queue(c, req)?;
    Ok(rw(c, req + OP_ID))
}

// ---------------------------------------------------------------------------
// EAFile_QueueClose (0x3dd5a0, `FILESYS_close`).

/// `int EAFile_QueueClose(handle, priority, userdata)`: queue a close of the file handle and
/// return the request's handle word. An archive's own handle cannot be closed (error 3).
pub fn ea_file_queue_close(
    c: &mut Cpu,
    handle: u32,
    priority: u32,
    userdata: u32,
) -> Result<u32, Unwound> {
    let req = call_adapt_alloc_request(c)?;
    let mut node = rw(c, FS_BIGLIST);
    set_type(c, req, T_CLOSE);
    ww(c, req + OP_PRIORITY, priority);
    ww(c, req + OP_USERDATA, userdata);
    ww(c, req + OP_HANDLE, handle);
    while node != 0 {
        if rw(c, node + BIG_HANDLE) == handle {
            fail_request(c, req, FERR_BIG_CLOSE)?;
            break;
        }
        node = rw(c, node + BIG_NEXT);
    }
    call_adapt_service_queue(c, req)?;
    Ok(rw(c, req + OP_ID))
}

// ---------------------------------------------------------------------------
// EAFile_AllocFileHandle / EAFile_FreeFileHandle (0x3de800, 0x3de8c0).

/// `HANDLE_def *EAFile_AllocFileHandle(void)`: under the mutex take the first unused handle
/// record (first word 0), mark it used and return it. With every handle taken the compiled body
/// spun forever: this halts.
pub fn ea_file_alloc_file_handle(c: &mut Cpu) -> Result<u32, Unwound> {
    crate::ea_mutex::call_lock(c, FS_MUTEX)?;
    let mut index = 0i32;
    while index < rw(c, FS_MAXOPEN) as i32 {
        let handle = rw(c, FS_HANDLES).wrapping_add((index as u32).wrapping_mul(H_SIZE));
        if rw(c, handle + H_INFO) == 0 {
            ww(c, handle + H_INFO, 1);
            break;
        }
        index += 1;
    }
    crate::ea_mutex::call_unlock(c, FS_MUTEX)?;
    if index == rw(c, FS_MAXOPEN) as i32 {
        halt(c, "EAFile_AllocFileHandle: no free file handle");
        return Ok(0);
    }
    Ok(rw(c, FS_HANDLES).wrapping_add((index as u32).wrapping_mul(H_SIZE)))
}

/// `void EAFile_FreeFileHandle(handle)`: under the mutex, clear the handle record (a free handle
/// is all zero).
pub fn ea_file_free_file_handle(c: &mut Cpu, handle: u32) -> Result<(), Unwound> {
    crate::ea_mutex::call_lock(c, FS_MUTEX)?;
    ssx3_game_libc::mem::call_ea_mem_set(c, handle, 0, H_SIZE)?;
    crate::ea_mutex::call_unlock(c, FS_MUTEX)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// EAFile_ServiceQueue (0x3ddfa8, `iFILESYS_ExecCommand`).

/// `void EAFile_ServiceQueue(req)`: put `req` (if any) in the queue behind every request of the
/// same or a higher priority (a lower number), then, when nothing is being served and the queue
/// is not paused, take the head (when its priority is allowed) and run it: open / exists (2, 8),
/// close (3), read (4), write (5), size (6); the others complete with their error word.
pub fn eafile_service_queue(c: &mut Cpu, req: u32) -> Result<(), Unwound> {
    crate::ea_mutex::call_lock(c, FS_MUTEX)?;
    if req != 0 {
        let head = rw(c, FS_QHEAD);
        ww(c, req + OP_NEXT, head);
        let mut prev = 0;
        if head != 0 {
            let head_priority = rw(c, head + OP_PRIORITY) as i32;
            let priority = rw(c, req + OP_PRIORITY) as i32;
            if priority >= head_priority {
                prev = rw(c, req + OP_NEXT);
                loop {
                    let next = rw(c, prev + OP_NEXT);
                    ww(c, req + OP_NEXT, next);
                    if next == 0 || priority < rw(c, next + OP_PRIORITY) as i32 {
                        break;
                    }
                    prev = rw(c, req + OP_NEXT);
                }
            }
        }
        if prev == 0 {
            ww(c, FS_QHEAD, req);
        } else {
            ww(c, prev + OP_NEXT, req);
        }
        let queued = rw(c, FS_QUEUED);
        ww(c, FS_QUEUED, queued.wrapping_add(1));
    }
    if rw(c, FS_EXEC) != 0 || rw(c, FS_PAUSED) != 0 {
        crate::ea_mutex::call_unlock(c, FS_MUTEX)?;
        return Ok(());
    }
    let mut run = rw(c, FS_QHEAD);
    if run != 0 {
        if (rw(c, FS_MINPRIO) as i32) < rw(c, run + OP_PRIORITY) as i32 {
            run = 0;
        } else {
            let queued = rw(c, FS_QUEUED);
            let next = rw(c, run + OP_NEXT);
            ww(c, FS_QUEUED, queued.wrapping_sub(1));
            ww(c, FS_QHEAD, next);
        }
    }
    ww(c, FS_EXEC, run);
    crate::ea_mutex::call_unlock(c, FS_MUTEX)?;
    if run == 0 {
        return Ok(());
    }
    if rw(c, run + OP_CANCELLED) != 0 {
        call_adapt_complete_request(c, 0)?;
        return Ok(());
    }
    match op_type(rw(c, run + OP_ID)) {
        T_OPEN | T_EXIST => service_open(c, run),
        T_CLOSE => {
            ww(c, run + OP_ERROR, 1);
            let handle = rw(c, run + OP_HANDLE);
            if handle != 0 {
                if rw(c, handle + H_BIGOFFSET) != 0 {
                    ww(c, run + OP_ERROR, 0);
                } else {
                    let file = rw(c, handle + H_INFO);
                    let result = call_adapt_platform_close(c, file)?;
                    ww(c, run + OP_ERROR, result);
                }
                let handle = rw(c, run + OP_HANDLE);
                call_adapt_free_file_handle(c, handle)?;
                ww(c, run + OP_HANDLE, 0);
            }
            let error = rw(c, run + OP_ERROR);
            call_adapt_complete_request(c, (error == 0) as u32)?;
            Ok(())
        }
        T_READ => {
            let amount = rw(c, run + OP_AMOUNT);
            if (amount as i32) <= 0 {
                call_adapt_complete_request(c, 1)?;
            } else {
                let handle = rw(c, run + OP_HANDLE);
                let bigoffset = rw(c, handle + H_BIGOFFSET);
                if bigoffset == 0 {
                    let file = rw(c, handle + H_INFO);
                    let offset = rw(c, run + OP_VALUE);
                    let data = rw(c, run + OP_DATA);
                    crate::ea_stream_file::call_platform_read_adapter(
                        c, file, data, offset, amount,
                    )?;
                } else {
                    let big = rw(c, handle + H_INFO);
                    let offset = bigoffset.wrapping_add(rw(c, run + OP_VALUE));
                    let data = rw(c, run + OP_DATA);
                    let archive = rw(c, big + BIG_HANDLE);
                    let file = rw(c, archive + H_INFO);
                    crate::ea_stream_file::call_platform_read_adapter(
                        c, file, data, offset, amount,
                    )?;
                }
            }
            Ok(())
        }
        T_WRITE => {
            let handle = rw(c, run + OP_HANDLE);
            let file = rw(c, handle + H_INFO);
            let data = rw(c, run + OP_DATA);
            let offset = rw(c, run + OP_VALUE);
            let amount = rw(c, run + OP_AMOUNT);
            call_adapt_platform_write(c, file, data, offset, amount)?;
            Ok(())
        }
        T_SIZE => {
            let handle = rw(c, run + OP_HANDLE);
            let length = rw(c, handle + H_LENGTH);
            ww(c, run + OP_VALUE, length);
            call_adapt_complete_request(c, 1)?;
            Ok(())
        }
        T_NULL | T_ADDBIG | T_DELBIG => {
            let error = rw(c, run + OP_ERROR);
            call_adapt_complete_request(c, (error == 0) as u32)?;
            Ok(())
        }
        _ => Ok(()),
    }
}

/// The open and exists commands of [`eafile_service_queue`] (`run` the request): the file
/// handle's name is a plain path, `|name` (an entry of any open archive) or `archive|name` (of
/// that archive). A plain path is opened on the platform (an exists request closes it again, an
/// open takes its size and start sector); a name that did not open that way is looked up in the
/// open archives. An exists request frees its handle and keeps the answer. Completes `run` with
/// whether the file was found.
fn service_open(c: &mut Cpu, run: u32) -> Result<(), Unwound> {
    lend(c, SERVICE_FRAME, |c, sp| {
        let big_name = sp + FRAME_BIG_NAME;
        let entry_name = sp + FRAME_ENTRY_NAME;
        // What the name asks for: bit 0 the platform file, bit 1 any archive, bit 2 the named one.
        let mut how = 1;
        c.sb(entry_name, 0);
        let handle = rw(c, run + OP_HANDLE);
        let bar = crate::ealib::call_adapt_strchr(c, handle + H_NAME, b'|' as u32)?;
        if bar == 0 {
            if rw(c, run + OP_VALUE) & 1 != 0 {
                how = 3;
                let name = rw(c, run + OP_HANDLE).wrapping_add(H_NAME);
                ssx3_game_libc::mem::call_strcpy(c, entry_name, name)?;
            }
        } else {
            if c.lb(handle + H_NAME) as i8 != b'|' as i8 {
                // `archive|name`: the archive's name into its buffer.
                let bar = crate::ealib::call_adapt_strchr(c, handle + H_NAME, b'|' as u32)?;
                how = 4;
                let handle = rw(c, run + OP_HANDLE);
                let length = bar.wrapping_sub(H_NAME).wrapping_sub(handle);
                c.sb(big_name, 0);
                let name = rw(c, run + OP_HANDLE).wrapping_add(H_NAME);
                gcall(c, STRNCPY, [big_name, name, length])?;
                c.sb(big_name.wrapping_add(length), 0);
            } else {
                how = 2;
            }
            // The entry name after the bar.
            let name = rw(c, run + OP_HANDLE).wrapping_add(H_NAME);
            let bar = crate::ealib::call_adapt_strchr(c, name, b'|' as u32)?;
            ssx3_game_libc::mem::call_strcpy(c, entry_name, bar.wrapping_add(1))?;
        }
        let mut found = false;
        if how & 1 != 0 {
            let handle = rw(c, run + OP_HANDLE);
            let flags = rw(c, run + OP_VALUE);
            let opened = call_adapt_platform_open(c, handle.wrapping_add(H_NAME), flags, handle)?;
            if opened != 0 {
                found = true;
                if op_type(rw(c, run + OP_ID)) == T_EXIST {
                    let handle = rw(c, run + OP_HANDLE);
                    let file = rw(c, handle + H_INFO);
                    call_adapt_platform_close(c, file)?;
                } else {
                    let handle = rw(c, run + OP_HANDLE);
                    let file = rw(c, handle + H_INFO);
                    let size = call_adapt_platform_get_size(c, file)?;
                    let handle = rw(c, run + OP_HANDLE);
                    ww(c, handle + H_LENGTH, size);
                    let file = rw(c, handle + H_INFO);
                    let sector = call_adapt_platform_get_lsn(c, file)?;
                    let handle = rw(c, run + OP_HANDLE);
                    ww(c, handle + H_STARTSECTOR, sector);
                }
            }
        }
        if !found && how & 6 != 0 {
            // Search the open archives.
            let named = how & 4 != 0;
            let mut big = rw(c, FS_BIGLIST);
            while big != 0 {
                let try_it = if named {
                    let archive = rw(c, big + BIG_HANDLE);
                    ssx3_game_libc::mem::call_strcmp(c, archive.wrapping_add(H_NAME), big_name)?
                        == 0
                } else {
                    true
                };
                if try_it {
                    let header = rw(c, big + BIG_HEADER);
                    let found_offset = sp + FRAME_FOUND_OFFSET;
                    let found_size = sp + FRAME_FOUND_SIZE;
                    c.g[T0][0] = sx(found_size);
                    let entry = gcall(
                        c,
                        BIG_FILE_FIND_ENTRY,
                        [header, entry_name, 0, found_offset],
                    )?;
                    if entry != 0 {
                        found = true;
                        let handle = rw(c, run + OP_HANDLE);
                        ww(c, handle + H_INFO, big);
                        let size = rw(c, found_size);
                        let handle = rw(c, run + OP_HANDLE);
                        ww(c, handle + H_LENGTH, size);
                        let handle = rw(c, run + OP_HANDLE);
                        let offset = rw(c, found_offset);
                        ww(c, handle + H_BIGOFFSET, offset);
                    }
                }
                big = rw(c, big + BIG_NEXT);
                if found {
                    break;
                }
            }
        }
        if op_type(rw(c, run + OP_ID)) == T_EXIST {
            let handle = rw(c, run + OP_HANDLE);
            call_adapt_free_file_handle(c, handle)?;
            ww(c, run + OP_VALUE, found as u32);
        }
        call_adapt_complete_request(c, found as u32)?;
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// EAFile_Startup / EAFile_Init / EAFile_CalcMemSize (0x3dcbd8, 0x3dcc88, 0x3dcd98).

/// `int EAFile_Startup(openFiles, dirFiles, requests)` (`FILESYS_init`): unless the layer is
/// started (returns 0), allocate its memory (`EAFile_CalcMemSize` bytes through the allocator
/// option, alignment 0x100), remember the block and return `EAFile_Init` of it.
pub fn ea_file_startup(
    c: &mut Cpu,
    open_files: u32,
    dir_files: u32,
    requests: u32,
) -> Result<u32, Unwound> {
    if rw(c, FS_MAXOPS) != 0 {
        return Ok(0);
    }
    let size = call_adapt_calc_mem_size(c, open_files, dir_files, requests)?;
    let alloc = rw(c, OPT_ALLOC);
    let mem = gcall(c, alloc, [STR_FILE_SYS, size, 0x100])?;
    ww(c, FS_MEM, mem);
    call_adapt_init(c, open_files, dir_files, requests, mem)
}

/// `int EAFile_Init(openFiles, dirFiles, requests, memory)` (`FILESYS_initadr`): zero counts take
/// the defaults (0x10, 0x3e8, 0x20). Unless the layer is started (returns 0): set the counts, the
/// mutex, clear the memory, lay the request slots out first and the handle slots after them, set
/// up the CD layer (`dirFiles` entries in the area after the handle slots) when the CD is
/// enabled, then the platform layer. Returns 1.
pub fn ea_file_init(
    c: &mut Cpu,
    open_files: u32,
    dir_files: u32,
    requests: u32,
    memory: u32,
) -> Result<u32, Unwound> {
    let open_files = if open_files != 0 { open_files } else { 0x10 };
    let dir_files = if dir_files != 0 { dir_files } else { 0x3e8 };
    let requests = if requests != 0 { requests } else { 0x20 };
    if rw(c, FS_MAXOPS) != 0 {
        return Ok(0);
    }
    ww(c, FS_MINPRIO, 0xff);
    ww(c, FS_MAXOPS, requests);
    ww(c, FS_MAXOPEN, open_files);
    call_adapt_mutex_init(c, FS_MUTEX)?;
    ww(c, FS_OPLIST, memory);
    let size = call_adapt_calc_mem_size(c, open_files, dir_files, requests)?;
    let oplist = rw(c, FS_OPLIST);
    ssx3_game_libc::mem::call_ea_mem_set(c, oplist, 0, size)?;
    let oplist = rw(c, FS_OPLIST);
    let handles = oplist.wrapping_add(rw(c, FS_MAXOPS).wrapping_mul(OP_SIZE));
    ww(c, FS_HANDLES, handles);
    let mut dir = 0;
    if rw(c, SET_CD_ENABLED) != 0 {
        let area = handles.wrapping_add(rw(c, FS_MAXOPEN).wrapping_mul(H_SIZE));
        dir = call_adapt_cd_init(c, dir_files, area)?;
    }
    call_adapt_platform_init(c, open_files, dir)?;
    Ok(1)
}

/// `u32 EAFile_CalcMemSize(openFiles, dirFiles, requests)` (`FILESYS_overhead`): the bytes of
/// the layer's memory: request slots, handle slots, directory entries (name length + 12 bytes
/// each) and 0x40; zero counts take the defaults.
pub fn ea_file_calc_mem_size(c: &mut Cpu, open_files: u32, dir_files: u32, requests: u32) -> u32 {
    let entry = rw(c, SET_NAMELEN).wrapping_add(0xc);
    let open_files = if open_files != 0 { open_files } else { 0x10 };
    let dir_files = if dir_files != 0 { dir_files } else { 0x3e8 };
    let requests = if requests != 0 { requests } else { 0x20 };
    requests
        .wrapping_mul(OP_SIZE)
        .wrapping_add(open_files.wrapping_mul(H_SIZE))
        .wrapping_add(dir_files.wrapping_mul(entry))
        .wrapping_add(0x40)
}

// ---------------------------------------------------------------------------
// EAFile_GetRequestStatus / Result / Bytes / SetRequestPriority / CancelRequest.

/// `int EAFile_GetRequestStatus(handle)` (`FILESYS_opstatus`): the request's status, or -3 for a
/// stale handle.
pub fn ea_file_get_request_status(c: &mut Cpu, req: u32) -> u32 {
    if !op_valid(c, req) {
        return -3i32 as u32;
    }
    let slot = op_slot(c, req);
    rw(c, slot + OP_STATUS)
}

/// `int EAFile_GetRequestResult(handle)` (`FILESYS_operror`): the request's error word, with no
/// check of the handle.
pub fn ea_file_get_request_result(c: &mut Cpu, req: u32) -> u32 {
    let slot = op_slot(c, req);
    rw(c, slot + OP_ERROR)
}

/// `void *EAFile_GetRequestBytes(handle)` (`FILESYS_opuserdata`): the request's user data word,
/// with no check of the handle.
pub fn ea_file_get_request_bytes(c: &mut Cpu, req: u32) -> u32 {
    let slot = op_slot(c, req);
    rw(c, slot + OP_USERDATA)
}

/// `void EAFile_SetRequestPriority(handle, priority)` (`FILESYS_priorityop`): for a live handle,
/// under the mutex, set the priority; with two or more requests queued, when this one is not the
/// one being served and is not busy and the priority changed, unlink it and insert it again
/// behind the requests of the same or a higher priority.
pub fn ea_file_set_request_priority(c: &mut Cpu, req: u32, priority: u32) -> Result<(), Unwound> {
    let slot = op_slot(c, req);
    if !op_valid(c, req) {
        return Ok(());
    }
    crate::ea_mutex::call_lock(c, FS_MUTEX)?;
    let old = rw(c, slot + OP_PRIORITY);
    ww(c, slot + OP_PRIORITY, priority);
    if (rw(c, FS_QUEUED) as i32) >= 2
        && slot != rw(c, FS_EXEC)
        && rw(c, slot + OP_STATUS) == 0
        && old != priority
    {
        // Unlink.
        let head = rw(c, FS_QHEAD);
        let next = rw(c, slot + OP_NEXT);
        let mut prev = 0;
        if head != 0 && head != slot {
            prev = head;
            loop {
                let after = rw(c, prev + OP_NEXT);
                if after == 0 || after == slot {
                    break;
                }
                prev = after;
            }
        }
        if prev != 0 {
            ww(c, prev + OP_NEXT, next);
        } else {
            ww(c, FS_QHEAD, next);
        }
        // Insert behind every request of the same or a higher priority.
        let head = rw(c, FS_QHEAD);
        ww(c, slot + OP_NEXT, head);
        let mut prev = 0;
        if head != 0 {
            let mine = rw(c, slot + OP_PRIORITY) as i32;
            if mine >= rw(c, head + OP_PRIORITY) as i32 {
                prev = rw(c, slot + OP_NEXT);
                loop {
                    let after = rw(c, prev + OP_NEXT);
                    ww(c, slot + OP_NEXT, after);
                    if after == 0 || mine < rw(c, after + OP_PRIORITY) as i32 {
                        break;
                    }
                    prev = rw(c, slot + OP_NEXT);
                }
            }
        }
        if prev != 0 {
            ww(c, prev + OP_NEXT, slot);
        } else {
            ww(c, FS_QHEAD, slot);
        }
    }
    crate::ea_mutex::call_unlock(c, FS_MUTEX)?;
    Ok(())
}

/// `u32 EAFile_CancelRequest(handle)` (`FILESYS_cancelop`): for a live handle of any type but
/// close (3) and delete-big (10) set the request's cancelled flag. The old body left a value in
/// `v0`: the slot after a cancel, 10 for the two types that cannot be cancelled, else the
/// handle's top 12 bits.
pub fn ea_file_cancel_request(c: &mut Cpu, req: u32) -> u32 {
    if !op_valid(c, req) {
        return req >> 20;
    }
    let ty = op_type(req);
    if ty == T_CLOSE || ty == T_DELBIG {
        return T_DELBIG;
    }
    let slot = op_slot(c, req);
    ww(c, slot + OP_CANCELLED, 1);
    slot
}

// ---------------------------------------------------------------------------
// EAFile_WaitRequest (0x3dd1d8, `FILESYS_waitop`).

/// `int EAFile_WaitRequest(handle)`: -3 for a stale handle; else wait until the request's
/// status is set and return it. A round runs the timer callbacks when the calling thread is the
/// current one and yields a tick otherwise, then checks the handle again. A request nothing
/// completes halts after a bound of rounds.
pub fn ea_file_wait_request(c: &mut Cpu, req: u32) -> Result<u32, Unwound> {
    if !op_valid(c, req) {
        return Ok(-3i32 as u32);
    }
    let slot = op_slot(c, req);
    let mut rounds = 0u32;
    while rw(c, slot + OP_STATUS) == 0 {
        if call_adapt_thread_is_current(c, 0)? != 0 {
            crate::ealib::call_adapt_timer_service_callbacks(c, 0)?;
        } else {
            call_adapt_thread_yield(c, 1)?;
        }
        if !op_valid(c, req) {
            return Ok(-3i32 as u32);
        }
        if rw(c, slot + OP_STATUS) != 0 {
            break;
        }
        rounds += 1;
        if rounds >= WAIT_ROUNDS {
            halt(c, "EAFile_WaitRequest: the request is never completed");
            return Ok(0);
        }
    }
    Ok(rw(c, slot + OP_STATUS))
}

// ---------------------------------------------------------------------------
// EAFile_QueueExists / QueueWrite / QueueGetSize / QueueNop.

/// `int EAFile_QueueExists(name, priority, userdata)` (`FILESYS_exists`): queue an exists
/// request for the name (copied into a new file handle; without one the request fails with
/// error 2) and return its handle word.
pub fn ea_file_queue_exists(
    c: &mut Cpu,
    name: u32,
    priority: u32,
    userdata: u32,
) -> Result<u32, Unwound> {
    let req = call_adapt_alloc_request(c)?;
    ww(c, req + OP_USERDATA, userdata);
    ww(c, req + OP_PRIORITY, priority);
    set_type(c, req, T_EXIST);
    ww(c, req + OP_VALUE, 1);
    let handle = call_adapt_alloc_file_handle(c)?;
    ww(c, req + OP_HANDLE, handle);
    if handle == 0 {
        fail_request(c, req, FERR_NO_HANDLES)?;
    }
    let dst = rw(c, req + OP_HANDLE).wrapping_add(H_NAME);
    gcall(c, STRNCPY, [dst, name, 0x100])?;
    call_adapt_service_queue(c, req)?;
    Ok(rw(c, req + OP_ID))
}

/// `int EAFile_QueueWrite(file, offset, buffer, size, priority, userdata)` (`FILESYS_write`):
/// queue a write and return the request's handle word. A null file fails the request (error 6).
pub fn ea_file_queue_write(
    c: &mut Cpu,
    file: u32,
    offset: u32,
    buffer: u32,
    size: u32,
    priority: u32,
    userdata: u32,
) -> Result<u32, Unwound> {
    let req = call_adapt_alloc_request(c)?;
    ww(c, req + OP_USERDATA, userdata);
    set_type(c, req, T_WRITE);
    if file == 0 {
        fail_request(c, req, FERR_INVALID_HANDLE)?;
    }
    ww(c, req + OP_HANDLE, file);
    ww(c, req + OP_PRIORITY, priority);
    ww(c, req + OP_AMOUNT, size);
    ww(c, req + OP_VALUE, offset);
    ww(c, req + OP_DATA, buffer);
    call_adapt_service_queue(c, req)?;
    Ok(rw(c, req + OP_ID))
}

/// `int EAFile_QueueGetSize(file, priority, userdata)` (`FILESYS_size`): a size request that is
/// complete at once with the file's length (status 1, value); a null file fails it (error 6).
/// Returns its handle word.
pub fn ea_file_queue_get_size(
    c: &mut Cpu,
    file: u32,
    priority: u32,
    userdata: u32,
) -> Result<u32, Unwound> {
    let req = call_adapt_alloc_request(c)?;
    ww(c, req + OP_USERDATA, userdata);
    ww(c, req + OP_PRIORITY, priority);
    set_type(c, req, T_SIZE);
    if file != 0 {
        let length = rw(c, file + H_LENGTH);
        ww(c, req + OP_STATUS, 1);
        ww(c, req + OP_VALUE, length);
    } else {
        fail_request(c, req, FERR_INVALID_HANDLE)?;
    }
    Ok(rw(c, req + OP_ID))
}

/// `int EAFile_QueueNop(_, priority, userdata)` (`FILESYS_null`): a request with no file and no
/// data that completes in queue order; returns its handle word.
pub fn ea_file_queue_nop(
    c: &mut Cpu,
    _unused: u32,
    priority: u32,
    userdata: u32,
) -> Result<u32, Unwound> {
    let req = call_adapt_alloc_request(c)?;
    ww(c, req + OP_USERDATA, userdata);
    ww(c, req + OP_PRIORITY, priority);
    set_type(c, req, T_NULL);
    call_adapt_service_queue(c, req)?;
    Ok(rw(c, req + OP_ID))
}

// ---------------------------------------------------------------------------
// EAFile_OnBigHeaderRead / EAFile_OnBigOpened (0x3dd8e8, 0x3dda10).

/// `void EAFile_OnBigHeaderRead(op, status, big)` (`iFILE_addbigreadcallback`): the read of an
/// archive's header finished. Give the archive and its add operation the file handle of the read,
/// release the read; free the buffer when it holds no archive header. When the buffer holds the
/// whole header, link the archive into the open list and run its add operation; else grow the
/// buffer to the header's size and read the header again with this callback.
pub fn ea_file_on_big_header_read(
    c: &mut Cpu,
    op: u32,
    _status: u32,
    big: u32,
) -> Result<(), Unwound> {
    let slot = op_slot(c, op);
    let handle = rw(c, slot + OP_HANDLE);
    let priority = rw(c, slot + OP_PRIORITY);
    let fop = rw(c, big + BIG_FOP);
    ww(c, big + BIG_HANDLE, handle);
    ww(c, fop + OP_HANDLE, handle);
    call_adapt_release_request(c, op)?;
    let header = rw(c, big + BIG_HEADER);
    if crate::ea_stream_file::call_get_type(c, header)? == 0 {
        let free = rw(c, OPT_FREE);
        let header = rw(c, big + BIG_HEADER);
        gcall(c, free, [header])?;
    }
    let header = rw(c, big + BIG_HEADER);
    let size = gcall(c, BIG_FILE_GET_HEADER_SIZE, [header])?;
    if (rw(c, big + BIG_HEADERSIZE) as i32) >= size as i32 {
        let head = rw(c, FS_BIGLIST);
        ww(c, big + BIG_NEXT, head);
        ww(c, FS_BIGLIST, big);
        let fop = rw(c, big + BIG_FOP);
        call_adapt_service_queue(c, fop)?;
    } else {
        let free = rw(c, OPT_FREE);
        let header = rw(c, big + BIG_HEADER);
        gcall(c, free, [header])?;
        ww(c, big + BIG_HEADERSIZE, size);
        let flags = rw(c, big + BIG_MEMFLAGS);
        let alloc = rw(c, OPT_ALLOC);
        let buffer = gcall(c, alloc, [STR_BIGFILE_BUF, size, flags])?;
        let file = rw(c, big + BIG_HANDLE);
        ww(c, big + BIG_HEADER, buffer);
        let read = gcall6(
            c,
            EA_FILE_QUEUE_READ,
            [file, 0, buffer, size],
            priority,
            big,
        )?;
        gcall(
            c,
            EA_FILE_SET_REQUEST_CALLBACK,
            [read, EA_FILE_ON_BIG_HEADER_READ],
        )?;
    }
    Ok(())
}

/// `void EAFile_OnBigOpened(op, status, big)` (`iFILE_addbigopencallback`): the open of an
/// archive finished. Release the open; when it succeeded (status 1) read the first 0x800 bytes
/// into the archive's header buffer with `EAFile_OnBigHeaderRead` as the callback, else fail the
/// add operation (error 4) and run it.
pub fn ea_file_on_big_opened(c: &mut Cpu, op: u32, status: u32, big: u32) -> Result<(), Unwound> {
    let slot = op_slot(c, op);
    let priority = rw(c, slot + OP_PRIORITY);
    let file = call_adapt_release_request(c, op)?;
    if status == 1 {
        let header = rw(c, big + BIG_HEADER);
        let read = gcall6(
            c,
            EA_FILE_QUEUE_READ,
            [file, 0, header, 0x800],
            priority,
            big,
        )?;
        gcall(
            c,
            EA_FILE_SET_REQUEST_CALLBACK,
            [read, EA_FILE_ON_BIG_HEADER_READ],
        )?;
    } else {
        let fop = rw(c, big + BIG_FOP);
        ww(c, fop + OP_ERROR, FERR_BIG_OPEN);
        let fop = rw(c, big + BIG_FOP);
        call_adapt_service_queue(c, fop)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Register adapters of the request layer.

fn adapt_release_request(c: &mut Cpu) {
    let req = arg(c, 0);
    guest_ret(c, |c| ea_file_release_request(c, req).map(Some));
}

fn adapt_str_icmp(c: &mut Cpu) {
    let (a, b) = (arg(c, 0), arg(c, 1));
    let v = eafile_str_icmp(c, a, b);
    set_ret(c, v);
    ret(c);
}

fn adapt_queue_read(c: &mut Cpu) {
    let a: [u32; 6] = [
        arg(c, 0),
        arg(c, 1),
        arg(c, 2),
        arg(c, 3),
        arg(c, 4),
        arg(c, 5),
    ];
    guest_ret(c, |c| {
        ea_file_queue_read(c, a[0], a[1], a[2], a[3], a[4], a[5]).map(Some)
    });
}

fn adapt_alloc_request(c: &mut Cpu) {
    guest_ret(c, |c| ea_file_alloc_request(c).map(Some));
}

fn adapt_queue_open(c: &mut Cpu) {
    let a: [u32; 4] = [arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3)];
    guest_ret(c, |c| {
        ea_file_queue_open(c, a[0], a[1], a[2], a[3]).map(Some)
    });
}

fn adapt_queue_close(c: &mut Cpu) {
    let a: [u32; 3] = [arg(c, 0), arg(c, 1), arg(c, 2)];
    guest_ret(c, |c| ea_file_queue_close(c, a[0], a[1], a[2]).map(Some));
}

fn adapt_alloc_file_handle(c: &mut Cpu) {
    guest_ret(c, |c| ea_file_alloc_file_handle(c).map(Some));
}

fn adapt_free_file_handle(c: &mut Cpu) {
    let handle = arg(c, 0);
    guest_ret(c, |c| ea_file_free_file_handle(c, handle).map(|_| None));
}

fn adapt_service_queue(c: &mut Cpu) {
    let req = arg(c, 0);
    guest_ret(c, |c| eafile_service_queue(c, req).map(|_| None));
}

fn adapt_startup(c: &mut Cpu) {
    let a: [u32; 3] = [arg(c, 0), arg(c, 1), arg(c, 2)];
    guest_ret(c, |c| ea_file_startup(c, a[0], a[1], a[2]).map(Some));
}

fn adapt_init(c: &mut Cpu) {
    let a: [u32; 4] = [arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3)];
    guest_ret(c, |c| ea_file_init(c, a[0], a[1], a[2], a[3]).map(Some));
}

fn adapt_calc_mem_size(c: &mut Cpu) {
    adapt(c, adapt_calc_mem_size_entry)
}

fn adapt_calc_mem_size_entry(c: &mut Cpu, args: &Args) -> Done {
    let a: [u32; 3] = [args.w(0), args.w(1), args.w(2)];
    Ok(Out::word(ea_file_calc_mem_size(c, a[0], a[1], a[2])))
}

fn adapt_get_request_status(c: &mut Cpu) {
    adapt(c, adapt_get_request_status_entry)
}

fn adapt_get_request_status_entry(c: &mut Cpu, a: &Args) -> Done {
    let req = a.w(0);
    Ok(Out::word(ea_file_get_request_status(c, req)))
}

fn adapt_get_request_result(c: &mut Cpu) {
    adapt(c, adapt_get_request_result_entry)
}

fn adapt_get_request_result_entry(c: &mut Cpu, a: &Args) -> Done {
    let req = a.w(0);
    Ok(Out::word(ea_file_get_request_result(c, req)))
}

fn adapt_get_request_bytes(c: &mut Cpu) {
    adapt(c, adapt_get_request_bytes_entry)
}

fn adapt_get_request_bytes_entry(c: &mut Cpu, a: &Args) -> Done {
    let req = a.w(0);
    Ok(Out::word(ea_file_get_request_bytes(c, req)))
}

fn adapt_set_request_priority(c: &mut Cpu) {
    let (req, priority) = (arg(c, 0), arg(c, 1));
    guest_ret(c, |c| {
        ea_file_set_request_priority(c, req, priority).map(|_| None)
    });
}

fn adapt_cancel_request(c: &mut Cpu) {
    adapt(c, adapt_cancel_request_entry)
}

fn adapt_cancel_request_entry(c: &mut Cpu, a: &Args) -> Done {
    let req = a.w(0);
    Ok(Out::word(ea_file_cancel_request(c, req)))
}

fn adapt_wait_request(c: &mut Cpu) {
    let req = arg(c, 0);
    guest_ret(c, |c| ea_file_wait_request(c, req).map(Some));
}

fn adapt_queue_exists(c: &mut Cpu) {
    let a: [u32; 3] = [arg(c, 0), arg(c, 1), arg(c, 2)];
    guest_ret(c, |c| ea_file_queue_exists(c, a[0], a[1], a[2]).map(Some));
}

fn adapt_queue_write(c: &mut Cpu) {
    let a: [u32; 6] = [
        arg(c, 0),
        arg(c, 1),
        arg(c, 2),
        arg(c, 3),
        arg(c, 4),
        arg(c, 5),
    ];
    guest_ret(c, |c| {
        ea_file_queue_write(c, a[0], a[1], a[2], a[3], a[4], a[5]).map(Some)
    });
}

fn adapt_queue_get_size(c: &mut Cpu) {
    let a: [u32; 3] = [arg(c, 0), arg(c, 1), arg(c, 2)];
    guest_ret(c, |c| ea_file_queue_get_size(c, a[0], a[1], a[2]).map(Some));
}

fn adapt_queue_nop(c: &mut Cpu) {
    let a: [u32; 3] = [arg(c, 0), arg(c, 1), arg(c, 2)];
    guest_ret(c, |c| ea_file_queue_nop(c, a[0], a[1], a[2]).map(Some));
}

fn adapt_on_big_header_read(c: &mut Cpu) {
    let a: [u32; 3] = [arg(c, 0), arg(c, 1), arg(c, 2)];
    guest_ret(c, |c| {
        ea_file_on_big_header_read(c, a[0], a[1], a[2]).map(|_| None)
    });
}

fn adapt_on_big_opened(c: &mut Cpu) {
    let a: [u32; 3] = [arg(c, 0), arg(c, 1), arg(c, 2)];
    guest_ret(c, |c| {
        ea_file_on_big_opened(c, a[0], a[1], a[2]).map(|_| None)
    });
}

// ---------------------------------------------------------------------------
// The synchronous wrappers, the archive mount list, the settings and the chunked transfer
// (`target/gate/native/n3/list-n3-w2-eafile.txt`). The queue, wait and release services they
// call are called by address, as the other functions of this unit do.

const EA_FILE_QUEUE_OPEN: u32 = 0x003d_d4e8;
const EA_FILE_QUEUE_CLOSE: u32 = 0x003d_d5a0;
const EA_FILE_QUEUE_EXISTS: u32 = 0x003d_d438;
const EA_FILE_QUEUE_GET_SIZE: u32 = 0x003d_d7e0;
const EA_FILE_QUEUE_MOUNT_BIG: u32 = 0x003d_dac0;
const EA_FILE_QUEUE_UNMOUNT_BIG: u32 = 0x003d_dc30;
#[cfg(test)]
const EA_FILE_WAIT_REQUEST: u32 = 0x003d_d1d8;
#[cfg(test)]
const EA_FILE_GET_REQUEST_STATUS: u32 = 0x003d_ce90;
const EA_FILE_TRANSFER_CHUNKED: u32 = 0x003d_eb50;
#[cfg(test)]
const EA_FILE_OPEN: u32 = 0x003d_ebf0;
#[cfg(test)]
const EA_FILE_GET_SIZE: u32 = 0x003d_ecf8;
#[cfg(test)]
const EA_FILE_CLOSE: u32 = 0x003d_eca0;
#[cfg(test)]
const EA_FILE_CALL_WITH_PRIORITY: u32 = 0x003d_ddf0;
const EA_FILE_GET_FILE_SIZE_WORKER: u32 = 0x003e_1728;
/// Request completion callbacks.
const EA_FILE_ON_BIG_OPENED: u32 = 0x003d_da10;
const EA_FILE_ON_BIG_UNMOUNTED: u32 = 0x003d_dc00;
const EA_FILE_ON_CHUNK_TRANSFERRED: u32 = 0x003d_ea48;

const FERR_NO_EXIST: u32 = 5;
const FERR_DEL_BIG: u32 = 7;
const FERR_REMOVE_BIG: u32 = 8;

/// The allocator options as the settings structure `EAFile_GetSettings`/`SetSettings` copy
/// (0x450c10): +4 malloc, +8 free, +0xc media mode, +0x10 name length, +0x14 use-disc flag,
/// +0x18 root, +0x1c device name.
const OPT_BASE: u32 = 0x0045_0c10;
const OPT_MODE: u32 = 0xc;
const OPT_NAMELEN: u32 = 0x10;
const OPT_USE_DISC: u32 = 0x14;
const OPT_ROOT: u32 = 0x18;
const OPT_DEVICE: u32 = 0x1c;
/// The priority the synchronous size and exists calls queue at.
const OPT_SYNC_PRIORITY: u32 = 0x0045_0c38;
/// `REAL_filedevice` (the host device name), `str_I` (the CD device prefix), the file systems
/// the build offers (bit 1: the host, low two bits 2: the host only), the one in use.
const SET_DEVICE: u32 = 0x0045_0c50;
const SET_STR_I: u32 = 0x0045_0c08;
const SET_AVAILABLE: u32 = 0x0045_0c48;
const SET_CURRENT: u32 = 0x0045_0c44;
/// The settings block the CD layer reads (root, name length, media mode, use-disc flag).
const SET_BLOCK: u32 = SET_ROOT;
const SET_USE_DISC: u32 = SET_ROOT + 0xc;
/// `currentdirectory` (0x100 bytes) and `"/"`.
const CURRENT_DIR: u32 = 0x0051_9af0;
const STR_SLASH_E: u32 = 0x0049_5d78;

/// The state of a chunked transfer (`syncblockio`'s descriptor, also reached by the chunk
/// callback `synccallback` through the pointer it is given).
const J_PRIORITY: u32 = 0;
const J_FILE: u32 = 4;
const J_OFFSET: u32 = 8;
const J_REMAINING: u32 = 0xc;
const J_DONE: u32 = 0x10;
const J_CHUNK: u32 = 0x14;
const J_BUFFER: u32 = 0x18;
const J_FN: u32 = 0x1c;
const J_REQUEST: u32 = 0x20;

// ---------------------------------------------------------------------------
// EAFile_QueueMountBig (0x3ddac0, `FILESYS_addbig`).

/// `int EAFile_QueueMountBig(name, memFlags, priority, userData)`: queue the addition of the
/// archive `name`. An archive of that name that is already mounted only gets the operation run
/// (the result is then the request itself, as the compiled body returned it). Otherwise a list
/// record and a 0x800-byte header buffer are allocated through the options' allocator, the
/// archive file is opened through the queue and the open's callback `EAFile_OnBigOpened` set;
/// the result is the request's handle word.
pub fn ea_file_queue_mount_big(
    c: &mut Cpu,
    name: u32,
    mem_flags: u32,
    priority: u32,
    userdata: u32,
) -> Result<u32, Unwound> {
    let mut node = rw(c, FS_BIGLIST);
    let req = call_adapt_alloc_request(c)?;
    ww(c, req + OP_USERDATA, userdata);
    ww(c, req + OP_PRIORITY, priority);
    set_type(c, req, T_ADDBIG);
    while node != 0 {
        let big = rw(c, node + BIG_HANDLE);
        if gcall(c, STRNCMP, [name, big + H_NAME, 0x100])? == 0 {
            ww(c, req + OP_HANDLE, big);
            call_adapt_service_queue(c, req)?;
            return Ok(req);
        }
        node = rw(c, node + BIG_NEXT);
    }
    let alloc = rw(c, OPT_MALLOC);
    let big = gcall(c, alloc, [name, 0x18, mem_flags])?;
    ww(c, big + BIG_FOP, req);
    ww(c, big + BIG_HEADERSIZE, 0x800);
    ww(c, big + BIG_MEMFLAGS, mem_flags);
    let alloc = rw(c, OPT_MALLOC);
    let header = gcall(c, alloc, [STR_BIGFILE_BUF, 0x800, mem_flags])?;
    ww(c, big + BIG_HEADER, header);
    let opened = call_adapt_queue_open(c, name, 1, priority, big)?;
    gcall(
        c,
        EA_FILE_SET_REQUEST_CALLBACK,
        [opened, EA_FILE_ON_BIG_OPENED],
    )?;
    Ok(rw(c, req + OP_ID))
}

// ---------------------------------------------------------------------------
// EAFile_OnBigUnmounted (0x3ddc00).

/// `void EAFile_OnBigUnmounted(request, status, remove)`: the archive's close finished: complete
/// it, then run the remove operation.
pub fn ea_file_on_big_unmounted(
    c: &mut Cpu,
    request: u32,
    _status: u32,
    remove: u32,
) -> Result<(), Unwound> {
    call_adapt_release_request(c, request)?;
    call_adapt_service_queue(c, remove)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// EAFile_QueueUnmountBig (0x3ddc30, `FILESYS_delbig`).

/// `int EAFile_QueueUnmountBig(bigHandle, priority, userData)`: queue the removal of an archive.
/// Error 7 when the archive's own file lies inside another archive, status -2 and error 8 when a
/// file opened from it is still open, error 5 when it is not in the list. Whatever the outcome
/// the record found (a missing one is the null record: its words are read at 0) is unlinked, its
/// header and itself freed, and the archive's file closed with `EAFile_OnBigUnmounted` as the
/// callback. Returns the request's handle word.
pub fn ea_file_queue_unmount_big(
    c: &mut Cpu,
    big_handle: u32,
    priority: u32,
    userdata: u32,
) -> Result<u32, Unwound> {
    let mut prev = 0u32;
    let mut big = rw(c, FS_BIGLIST);
    let req = call_adapt_alloc_request(c)?;
    let files = rw(c, FS_HANDLES);
    ww(c, req + OP_USERDATA, userdata);
    ww(c, req + OP_PRIORITY, priority);
    set_type(c, req, T_DELBIG);
    if rw(c, big_handle + H_BIGOFFSET) != 0 {
        ww(c, req + OP_ERROR, FERR_DEL_BIG);
    }
    // A file opened out of an archive keeps the archive's record in its info word.
    let open = rw(c, FS_MAXOPEN) as i32;
    for i in 0..open {
        let file = files.wrapping_add((i as u32).wrapping_mul(H_SIZE));
        if file != 0 && rw(c, file + H_BIGOFFSET) != 0 {
            let owner = rw(c, file + H_INFO);
            if rw(c, owner + BIG_HANDLE) == big_handle {
                ww(c, req + OP_STATUS, -2i32 as u32);
                ww(c, req + OP_ERROR, FERR_REMOVE_BIG);
                break;
            }
        }
    }
    while big != 0 && rw(c, big + BIG_HANDLE) != big_handle {
        prev = big;
        big = rw(c, big + BIG_NEXT);
    }
    if big == 0 {
        ww(c, req + OP_ERROR, FERR_NO_EXIST);
    }
    if prev == 0 {
        let head = rw(c, FS_BIGLIST);
        let next = rw(c, head + BIG_NEXT);
        ww(c, FS_BIGLIST, next);
    } else {
        let next = rw(c, big + BIG_NEXT);
        ww(c, prev + BIG_NEXT, next);
    }
    let free = rw(c, OPT_FREE);
    let header = rw(c, big + BIG_HEADER);
    gcall(c, free, [header])?;
    let free = rw(c, OPT_FREE);
    gcall(c, free, [big])?;
    let closed = call_adapt_queue_close(c, big_handle, priority, req)?;
    gcall(
        c,
        EA_FILE_SET_REQUEST_CALLBACK,
        [closed, EA_FILE_ON_BIG_UNMOUNTED],
    )?;
    Ok(rw(c, req + OP_ID))
}

// ---------------------------------------------------------------------------
// EAFile_CallWithPriority / SetPriority (0x3dddf0, 0x3dde50).

/// `int EAFile_CallWithPriority(fn, _, priority, arg)` (`FILESYS_atomic`): call `fn(priority,
/// arg)` with the queue's priority limit set to `priority`, restore the limit, run the queue and
/// return `fn`'s result.
pub fn ea_file_call_with_priority(
    c: &mut Cpu,
    func: u32,
    priority: u32,
    arg: u32,
) -> Result<u32, Unwound> {
    let limit = rw(c, FS_MINPRIO);
    ww(c, FS_MINPRIO, priority);
    let result = gcall(c, func, [priority, arg])?;
    ww(c, FS_MINPRIO, limit);
    call_adapt_service_queue(c, 0)?;
    Ok(result)
}

/// `void EAFile_SetPriority(priority)`: set the queue's priority limit and run the queue.
pub fn ea_file_set_priority(c: &mut Cpu, priority: u32) -> Result<(), Unwound> {
    ww(c, FS_MINPRIO, priority);
    call_adapt_service_queue(c, 0)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// EAFile_SetRootPath / GetRootPath (0x3dde78, 0x3ddf80).

/// `void EAFile_SetRootPath(path)` (`FILESYS_setcurrentpath`): the CD device prefix selects file
/// system 1 (ignored when only the host is available) and is skipped; the host device's name
/// selects system 2 (ignored unless the host is available) and is skipped. The rest becomes the
/// current directory, with a closing `/` added when it is not full and does not end in one.
pub fn ea_file_set_root_path(c: &mut Cpu, path: u32) -> Result<(), Unwound> {
    let device = rw(c, SET_DEVICE);
    let n = ssx3_game_lib::memory::call_strlen_a(c, device)?;
    let str_i = rw(c, SET_STR_I);
    let mut path = path;
    if gcall(c, STRNCMP, [path, str_i, 3])? == 0 {
        if rw(c, SET_AVAILABLE) & 3 == 2 {
            return Ok(());
        }
        ww(c, SET_CURRENT, 1);
        path = path.wrapping_add(3);
    } else {
        let device = rw(c, SET_DEVICE);
        if gcall(c, STRNCMP, [path, device, n])? == 0 {
            if rw(c, SET_AVAILABLE) & 2 == 0 {
                return Ok(());
            }
            ww(c, SET_CURRENT, 2);
            path = path.wrapping_add(n);
        }
    }
    ssx3_game_libc::mem::call_strcpy(c, CURRENT_DIR, path)?;
    if c.lb(CURRENT_DIR + 0xff) != 0 {
        return Ok(());
    }
    let len = ssx3_game_lib::memory::call_strlen_a(c, CURRENT_DIR)? as i32;
    if len > 0 && c.lb(CURRENT_DIR.wrapping_add(len as u32).wrapping_sub(1)) as u8 != b'/' {
        crate::string::call_strcat(c, CURRENT_DIR, STR_SLASH_E)?;
    }
    Ok(())
}

/// `char *EAFile_GetRootPath(out)` (`FILESYS_getcurrentpath`): copy the current directory (0x100
/// bytes) to `out`; `strncpy`'s result.
pub fn ea_file_get_root_path(c: &mut Cpu, out: u32) -> Result<u32, Unwound> {
    gcall(c, STRNCPY, [out, CURRENT_DIR, 0x100])
}

// ---------------------------------------------------------------------------
// EAFile_ParseBigPath (0x3de4d0, `FILESYS_bypassqueuefileinfo`).

/// `int EAFile_ParseBigPath(name, flags, out)`: look a file up at once, without the queue, and
/// store its size (0 when absent) at `out`; 1 when found. `name` is a plain name (a platform
/// file; also searched in the mounted archives when bit 0 of `flags` is set), `|entry` (any
/// mounted archive) or `archive|entry` (the archive of that name). A platform file is opened,
/// sized and closed; an archive entry's size is the one `BigFile_FindEntry` stores.
pub fn ea_file_parse_big_path(
    c: &mut Cpu,
    name: u32,
    flags: u32,
    out: u32,
) -> Result<u32, Unwound> {
    parse_big_path_result(c, name, flags, |c, size| ww(c, out, size))
        .map(|size| size.is_some() as u32)
}

// These buffers still cross guest-pointer ABIs. The result itself does not: `Some(0)` is a
// found, empty file, and `None` is absent. Compatibility stores happen here, not on return:
// `out` may alias `name` or guest state, and the platform close can observe/change it.
fn parse_big_path_result(
    c: &mut Cpu,
    name: u32,
    flags: u32,
    mut write_size: impl FnMut(&mut Cpu, u32),
) -> Result<Option<u32>, Unwound> {
    lend(c, 0x280, |c, sp| {
        let archive = sp;
        let entry = sp + 0x100;
        let handle_slot = sp + 0x200;
        let found_slot = sp + 0x204;
        let size_slot = sp + 0x208;
        let mut found = None;
        write_size(c, 0);
        c.sb(entry, 0);
        // What the name asks for: bit 0 the platform file, bit 1 any archive, bit 2 the named one.
        let how;
        if gcall_wide(c, STRCHR, [name, b'|' as u32])? != 0 {
            if c.lb(name) as i8 != b'|' as i8 {
                let bar = crate::ealib::call_adapt_strchr(c, name, b'|' as u32)?;
                how = 4;
                let length = bar.wrapping_sub(name);
                gcall(c, STRNCPY, [archive, name, length])?;
                c.sb(archive.wrapping_add(length), 0);
            } else {
                how = 2;
            }
            let bar = crate::ealib::call_adapt_strchr(c, name, b'|' as u32)?;
            ssx3_game_libc::mem::call_strcpy(c, entry, bar.wrapping_add(1))?;
        } else if flags & 1 != 0 {
            how = 3;
            ssx3_game_libc::mem::call_strcpy(c, entry, name)?;
        } else {
            how = 1;
        }
        if how & 1 != 0 && gcall_wide(c, EA_FILE_PLATFORM_OPEN, [name, flags, handle_slot])? != 0 {
            let handle = rw(c, handle_slot);
            let size = call_adapt_platform_get_size(c, handle)?;
            // Read again, as the game does: the open's callee may keep the word's address.
            let handle = rw(c, handle_slot);
            found = Some(size);
            write_size(c, size);
            call_adapt_platform_close(c, handle)?;
        }
        if found.is_none() && how & 6 != 0 {
            let mut node = rw(c, FS_BIGLIST);
            while node != 0 && found.is_none() {
                if how & 4 != 0 {
                    let big_name = rw(c, node + BIG_HANDLE).wrapping_add(H_NAME);
                    if gcall_wide(c, STRCMP, [big_name, archive])? != 0 {
                        node = rw(c, node + BIG_NEXT);
                        continue;
                    }
                }
                let header = rw(c, node + BIG_HEADER);
                if gcall_wide(
                    c,
                    BIG_FILE_FIND_ENTRY,
                    [header, entry, 0, found_slot, size_slot],
                )? != 0
                {
                    let size = rw(c, size_slot);
                    found = Some(size);
                    write_size(c, size);
                }
                node = rw(c, node + BIG_NEXT);
            }
        }
        Ok(found)
    })
}

// ---------------------------------------------------------------------------
// EAFile_QueueSignalStub (0x3de668).

/// `void EAFile_QueueSignalStub()`: the signal of a request that cannot run is an empty
/// function in this build.
pub fn ea_file_queue_signal_stub(_c: &mut Cpu) {}

// ---------------------------------------------------------------------------
// EAFile_GetSettings / SetSettings (0x3de928, 0x3de9b8).

/// An owned snapshot of all nine words of `EAFile_GetSettings`' options. `size` is the
/// options' stored size word, not the size requested by a pointer-ABI caller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileSettings {
    pub size: u32,
    pub malloc: u32,
    pub free: u32,
    pub media_mode: u32,
    pub name_length: u32,
    pub use_disc: u32,
    pub root: u32,
    pub device: u32,
    pub builtin_files: u32,
}

fn refresh_file_settings(c: &mut Cpu) {
    let root = rw(c, SET_ROOT);
    let device = rw(c, SET_DEVICE);
    let use_disc = rw(c, SET_USE_DISC);
    let namelen = rw(c, SET_NAMELEN);
    ww(c, OPT_BASE + OPT_ROOT, root);
    ww(c, OPT_BASE + OPT_NAMELEN, namelen);
    ww(c, OPT_BASE + OPT_USE_DISC, (use_disc != 0) as u32);
    ww(c, OPT_BASE + OPT_DEVICE, device);
}

/// Refresh the same options as the pointer producer at this query point, without a guest
/// output buffer. Later changes to the options or live settings do not change this snapshot.
pub fn ea_file_get_settings_value(c: &mut Cpu) -> FileSettings {
    refresh_file_settings(c);
    FileSettings {
        size: rw(c, OPT_BASE),
        malloc: rw(c, OPT_MALLOC),
        free: rw(c, OPT_FREE),
        media_mode: rw(c, OPT_BASE + OPT_MODE),
        name_length: rw(c, OPT_BASE + OPT_NAMELEN),
        use_disc: rw(c, OPT_BASE + OPT_USE_DISC),
        root: rw(c, OPT_BASE + OPT_ROOT),
        device: rw(c, OPT_BASE + OPT_DEVICE),
        builtin_files: rw(c, OPT_BUILTIN),
    }
}

/// `int EAFile_GetSettings(out)`: refresh the options structure from the settings block (name
/// length, use-disc flag, root, device) and copy it to `out` (its first word is its size; a
/// larger one than the known 36 bytes is cleared first). Always 1.
pub fn ea_file_get_settings(c: &mut Cpu, out: u32) -> Result<u32, Unwound> {
    let size = rw(c, out);
    if size as i32 >= 37 {
        crate::ea_mem_zero::call_mem_zero(c, out, size)?;
    }
    refresh_file_settings(c);
    ssx3_game_libc::mem::call_ea_mem_copy(c, out, OPT_BASE, size)?;
    Ok(1)
}

/// `int EAFile_SetSettings(settings)`: copy `settings` (its first word is its size; a smaller
/// one than 36 bytes clears the options structure first) over the options structure and set the
/// settings block (root, name length, media mode, use-disc flag) and the device name from it.
/// Always 1.
pub fn ea_file_set_settings(c: &mut Cpu, settings: u32) -> Result<u32, Unwound> {
    if (rw(c, settings) as i32) < 36 {
        crate::ea_mem_zero::call_mem_zero(c, OPT_BASE, 0x24)?;
    }
    let size = rw(c, settings);
    ssx3_game_libc::mem::call_ea_mem_copy(c, OPT_BASE, settings, size)?;
    let root = rw(c, OPT_BASE + OPT_ROOT);
    let device = rw(c, OPT_BASE + OPT_DEVICE);
    let namelen = rw(c, OPT_BASE + OPT_NAMELEN);
    let mode = rw(c, OPT_BASE + OPT_MODE);
    let use_disc = rw(c, OPT_BASE + OPT_USE_DISC);
    ww(c, SET_BLOCK, root);
    ww(c, SET_USE_DISC, use_disc);
    ww(c, SET_DEVICE, device);
    ww(c, SET_NAMELEN, namelen);
    ww(c, SET_MMODE, mode);
    Ok(1)
}

// ---------------------------------------------------------------------------
// EAFile_OnChunkTransferred / EAFile_TransferChunked (0x3dea48, 0x3deb50).

/// `void EAFile_OnChunkTransferred(request, status, job)` (`synccallback`): a chunk of a
/// blocking transfer finished. Complete it; on success advance the offset, buffer and total by
/// the bytes it moved, stop when it came back short or nothing remains, else start the next
/// chunk (at most 0x8000 bytes) through the job's transfer function with this callback. Every
/// other end clears the remaining count.
pub fn ea_file_on_chunk_transferred(
    c: &mut Cpu,
    request: u32,
    status: u32,
    job: u32,
) -> Result<(), Unwound> {
    let moved = call_adapt_release_request(c, request)?;
    ww(c, job + J_REQUEST, 0);
    if status != 1 {
        ww(c, job + J_REMAINING, 0);
        return Ok(());
    }
    let offset = rw(c, job + J_OFFSET).wrapping_add(moved);
    ww(c, job + J_OFFSET, offset);
    let buffer = rw(c, job + J_BUFFER).wrapping_add(moved);
    ww(c, job + J_BUFFER, buffer);
    let done = rw(c, job + J_DONE).wrapping_add(moved);
    ww(c, job + J_DONE, done);
    if (moved as i32) < rw(c, job + J_CHUNK) as i32 {
        ww(c, job + J_REMAINING, 0);
    } else {
        let left = rw(c, job + J_REMAINING).wrapping_sub(moved);
        ww(c, job + J_REMAINING, left);
    }
    let left = rw(c, job + J_REMAINING) as i32;
    if left <= 0 {
        return Ok(());
    }
    let chunk = if left > 0x8000 { 0x8000 } else { left as u32 };
    ww(c, job + J_CHUNK, chunk);
    let file = rw(c, job + J_FILE);
    let offset = rw(c, job + J_OFFSET);
    let buffer = rw(c, job + J_BUFFER);
    let chunk = rw(c, job + J_CHUNK);
    let func = rw(c, job + J_FN);
    let priority = rw(c, job + J_PRIORITY);
    let next = gcall6(c, func, [file, offset, buffer, chunk], priority, job)?;
    ww(c, job + J_REQUEST, next);
    if next == 0 {
        ww(c, job + J_REMAINING, 0);
    } else {
        gcall(
            c,
            EA_FILE_SET_REQUEST_CALLBACK,
            [next, EA_FILE_ON_CHUNK_TRANSFERRED],
        )?;
    }
    Ok(())
}

/// `int EAFile_TransferChunked(file, offset, buffer, bytes, priority, fn)` (`syncblockio`): a
/// blocking transfer in chunks of at most 0x8000 bytes. `fn(file, offset, buffer, chunk,
/// priority, job)` queues one chunk; the job lives in this function's frame and
/// `EAFile_OnChunkTransferred` chains the next chunks from the completion callback while this
/// waits for the current request until nothing remains. Returns the bytes moved.
pub fn ea_file_transfer_chunked(
    c: &mut Cpu,
    file: u32,
    offset: u32,
    buffer: u32,
    bytes: u32,
    priority: u32,
    func: u32,
) -> Result<u32, Unwound> {
    lend(c, 0x40, |c, job| {
        ww(c, job + J_PRIORITY, priority);
        ww(c, job + J_FILE, file);
        ww(c, job + J_OFFSET, offset);
        ww(c, job + J_REMAINING, bytes);
        ww(c, job + J_DONE, 0);
        ww(c, job + J_CHUNK, bytes);
        ww(c, job + J_BUFFER, buffer);
        ww(c, job + J_FN, func);
        if 0x8000 < rw(c, job + J_CHUNK) as i32 {
            ww(c, job + J_CHUNK, 0x8000);
        }
        let chunk = rw(c, job + J_CHUNK);
        let request = gcall6(c, func, [file, offset, buffer, chunk], priority, job)?;
        ww(c, job + J_REQUEST, request);
        if request != 0 {
            gcall(
                c,
                EA_FILE_SET_REQUEST_CALLBACK,
                [request, EA_FILE_ON_CHUNK_TRANSFERRED],
            )?;
            let mut rounds = 0u32;
            loop {
                let request = rw(c, job + J_REQUEST);
                call_adapt_wait_request(c, request)?;
                if rw(c, job + J_REMAINING) == 0 && rw(c, job + J_REQUEST) == 0 {
                    break;
                }
                rounds += 1;
                if rounds >= WAIT_ROUNDS {
                    halt(c, "EAFile_TransferChunked: the transfer never ends");
                    break;
                }
            }
        }
        Ok(rw(c, job + J_DONE))
    })
}

// ---------------------------------------------------------------------------
// The synchronous wrappers: Open, Read, Close, GetSize, MountBig, UnmountBig, Exists.

/// Queue a request with `queue(a)`, wait for it and release it: the release's result, or `None`
/// when nothing could be queued.
fn queued_result(c: &mut Cpu, queue: u32, a: [u32; 3]) -> Result<Option<u32>, Unwound> {
    let req = gcall(c, queue, a)?;
    if req == 0 {
        return Ok(None);
    }
    call_adapt_wait_request(c, req)?;
    Ok(Some(call_adapt_release_request(c, req)?))
}

/// Queue a request with `queue(a)` and return its success flag and released result. Nothing
/// queued is explicitly `(false, 0)`; other statuses still retain the release's result.
fn queued_status_value(c: &mut Cpu, queue: u32, a: [u32; 4]) -> Result<(bool, u32), Unwound> {
    let req = gcall(c, queue, a)?;
    if req == 0 {
        return Ok((false, 0));
    }
    call_adapt_wait_request(c, req)?;
    let status = call_adapt_get_request_status(c, req)?;
    let result = call_adapt_release_request(c, req)?;
    Ok((status == 1, result))
}

/// Store only after queueing failed or release returned, so aliases and callback writes keep
/// the pointer ABI's original ordering. Unwinding leaves the output untouched by this wrapper.
fn queued_status(c: &mut Cpu, queue: u32, a: [u32; 4], out: u32) -> Result<u32, Unwound> {
    let (succeeded, result) = queued_status_value(c, queue, a)?;
    ww(c, out, result);
    Ok(succeeded as u32)
}

/// `int EAFile_Open(name, flags, priority, out)` (`FILESYS_opensync`): open and wait; the file
/// handle goes to `out`, the result is 1 when the open succeeded.
pub fn ea_file_open(
    c: &mut Cpu,
    name: u32,
    flags: u32,
    priority: u32,
    out: u32,
) -> Result<u32, Unwound> {
    queued_status(c, EA_FILE_QUEUE_OPEN, [name, flags, priority, 0], out)
}

/// [`ea_file_open`] without the output word: `(succeeded, handle)`, the handle being the value
/// `ea_file_open` stores through `out` (0 when nothing could be queued).
pub fn ea_file_open_value(
    c: &mut Cpu,
    name: u32,
    flags: u32,
    priority: u32,
) -> Result<(bool, u32), Unwound> {
    queued_status_value(c, EA_FILE_QUEUE_OPEN, [name, flags, priority, 0])
}

/// `int EAFile_Read(file, offset, buffer, bytes, priority)`: a chunked transfer with
/// `EAFile_QueueRead` as the chunk function.
pub fn ea_file_read(
    c: &mut Cpu,
    file: u32,
    offset: u32,
    buffer: u32,
    bytes: u32,
    priority: u32,
) -> Result<u32, Unwound> {
    gcall6(
        c,
        EA_FILE_TRANSFER_CHUNKED,
        [file, offset, buffer, bytes],
        priority,
        EA_FILE_QUEUE_READ,
    )
}

/// `int EAFile_Close(file, priority)` (`FILESYS_closesync`): close and wait; 1 when anything was
/// released.
pub fn ea_file_close(c: &mut Cpu, file: u32, priority: u32) -> Result<u32, Unwound> {
    let r = queued_result(c, EA_FILE_QUEUE_CLOSE, [file, priority, 0])?;
    Ok(r.is_some_and(|r| r != 0) as u32)
}

/// `int EAFile_GetSize(file, priority)`: query the size and wait; the released size, 0 when
/// nothing could be queued.
pub fn ea_file_get_size(c: &mut Cpu, file: u32, priority: u32) -> Result<u32, Unwound> {
    Ok(queued_result(c, EA_FILE_QUEUE_GET_SIZE, [file, priority, 0])?.unwrap_or(0))
}

/// A completed synchronous mount, including its released handle when the status is not 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MountBigResult {
    pub succeeded: bool,
    pub handle: u32,
}

/// Mount an archive without a guest output buffer. Nothing queued is a failed mount with
/// handle 0; a queued request retains its released handle independently of its success flag.
pub fn ea_file_mount_big_value(
    c: &mut Cpu,
    name: u32,
    mem_flags: u32,
    priority: u32,
) -> Result<MountBigResult, Unwound> {
    let (succeeded, handle) =
        queued_status_value(c, EA_FILE_QUEUE_MOUNT_BIG, [name, mem_flags, priority, 0])?;
    Ok(MountBigResult { succeeded, handle })
}

/// `int EAFile_MountBig(name, memFlags, priority, out)`: mount an archive and wait; the result
/// goes to `out`, the return value is 1 when the mount finished with status 1.
pub fn ea_file_mount_big(
    c: &mut Cpu,
    name: u32,
    mem_flags: u32,
    priority: u32,
    out: u32,
) -> Result<u32, Unwound> {
    queued_status(
        c,
        EA_FILE_QUEUE_MOUNT_BIG,
        [name, mem_flags, priority, 0],
        out,
    )
}

/// `int EAFile_UnmountBig(bigHandle, priority)`: remove an archive and wait; 1 when anything
/// was released.
pub fn ea_file_unmount_big(c: &mut Cpu, big_handle: u32, priority: u32) -> Result<u32, Unwound> {
    let r = queued_result(c, EA_FILE_QUEUE_UNMOUNT_BIG, [big_handle, priority, 0])?;
    Ok(r.is_some_and(|r| r != 0) as u32)
}

/// `int EAFile_Exists(name, priority)`: check for the file and wait; 1 when anything was
/// released.
pub fn ea_file_exists(c: &mut Cpu, name: u32, priority: u32) -> Result<u32, Unwound> {
    let r = queued_result(c, EA_FILE_QUEUE_EXISTS, [name, priority, 0])?;
    Ok(r.is_some_and(|r| r != 0) as u32)
}

/// `int EAFile_ExistsDefault(name)`: [`ea_file_exists`] at the synchronous priority option.
pub fn ea_file_exists_default(c: &mut Cpu, name: u32) -> Result<u32, Unwound> {
    let priority = rw(c, OPT_SYNC_PRIORITY);
    call_adapt_exists(c, name, priority)
}

// ---------------------------------------------------------------------------
// EAFile_GetFileSizeWorker / GetFileSizeEx / GetFileSize (0x3e1728, 0x3e1798, 0x3e17d8).

/// `int EAFile_GetFileSizeWorker(priority, request)`: `request` points at the path (first
/// word). Open the file, ask its size and close it (both at `priority - 1`); 0 when the open
/// fails.
pub fn ea_file_get_file_size_worker(
    c: &mut Cpu,
    priority: u32,
    request: u32,
) -> Result<u32, Unwound> {
    let path = rw(c, request);
    let Some(file) = open_file(c, path, priority, 0x40)? else {
        return Ok(0);
    };
    let inner = priority.wrapping_sub(1);
    let size = call_adapt_get_size(c, file, inner)?;
    call_adapt_close(c, file, inner)?;
    Ok(size)
}

/// The file's size through the worker, run by [`ea_file_call_with_priority`] at the synchronous
/// priority option; `flag` is the request's second word (+0xc).
fn file_size_request(c: &mut Cpu, path: u32, flag: u32) -> Result<u32, Unwound> {
    lend(c, 0x30, |c, sp| {
        ww(c, sp, path);
        ww(c, sp + 0xc, flag);
        let priority = rw(c, OPT_SYNC_PRIORITY);
        call_adapt_call_with_priority(c, EA_FILE_GET_FILE_SIZE_WORKER, 0, priority, sp)
    })
}

/// `int EAFile_GetFileSizeEx(path)`: the size of a file, with the request's flag word set.
pub fn ea_file_get_file_size_ex(c: &mut Cpu, path: u32) -> Result<u32, Unwound> {
    file_size_request(c, path, 1)
}

/// `int EAFile_GetFileSize(path)`: the size of a file, with the request's flag word clear.
pub fn ea_file_get_file_size(c: &mut Cpu, path: u32) -> Result<u32, Unwound> {
    file_size_request(c, path, 0)
}

// ---------------------------------------------------------------------------
// Register adapters of this list.

fn adapt_queue_mount_big(c: &mut Cpu) {
    let a: [u32; 4] = [arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3)];
    guest_ret(c, |c| {
        ea_file_queue_mount_big(c, a[0], a[1], a[2], a[3]).map(Some)
    });
}

fn adapt_on_big_unmounted(c: &mut Cpu) {
    let a: [u32; 3] = [arg(c, 0), arg(c, 1), arg(c, 2)];
    guest_ret(c, |c| {
        ea_file_on_big_unmounted(c, a[0], a[1], a[2]).map(|_| None)
    });
}

fn adapt_queue_unmount_big(c: &mut Cpu) {
    let a: [u32; 3] = [arg(c, 0), arg(c, 1), arg(c, 2)];
    guest_ret(c, |c| {
        ea_file_queue_unmount_big(c, a[0], a[1], a[2]).map(Some)
    });
}

fn adapt_call_with_priority(c: &mut Cpu) {
    let a: [u32; 4] = [arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3)];
    guest_ret(c, |c| {
        ea_file_call_with_priority(c, a[0], a[2], a[3]).map(Some)
    });
}

fn adapt_set_priority(c: &mut Cpu) {
    let priority = arg(c, 0);
    guest_ret(c, |c| ea_file_set_priority(c, priority).map(|_| None));
}

fn adapt_set_root_path(c: &mut Cpu) {
    let path = arg(c, 0);
    guest_ret(c, |c| ea_file_set_root_path(c, path).map(|_| None));
}

fn adapt_get_root_path(c: &mut Cpu) {
    let out = arg(c, 0);
    guest_ret(c, |c| ea_file_get_root_path(c, out).map(Some));
}

fn adapt_parse_big_path(c: &mut Cpu) {
    let a: [u32; 3] = [arg(c, 0), arg(c, 1), arg(c, 2)];
    guest_ret(c, |c| ea_file_parse_big_path(c, a[0], a[1], a[2]).map(Some));
}

fn adapt_queue_signal_stub(c: &mut Cpu) {
    adapt(c, adapt_queue_signal_stub_entry)
}

fn adapt_queue_signal_stub_entry(c: &mut Cpu, _: &Args) -> Done {
    ea_file_queue_signal_stub(c);
    Ok(Out::VOID)
}

fn adapt_get_settings(c: &mut Cpu) {
    let out = arg(c, 0);
    guest_ret(c, |c| ea_file_get_settings(c, out).map(Some));
}

fn adapt_set_settings(c: &mut Cpu) {
    let settings = arg(c, 0);
    guest_ret(c, |c| ea_file_set_settings(c, settings).map(Some));
}

fn adapt_on_chunk_transferred(c: &mut Cpu) {
    let a: [u32; 3] = [arg(c, 0), arg(c, 1), arg(c, 2)];
    guest_ret(c, |c| {
        ea_file_on_chunk_transferred(c, a[0], a[1], a[2]).map(|_| None)
    });
}

fn adapt_transfer_chunked(c: &mut Cpu) {
    let a: [u32; 6] = [
        arg(c, 0),
        arg(c, 1),
        arg(c, 2),
        arg(c, 3),
        arg(c, 4),
        arg(c, 5),
    ];
    guest_ret(c, |c| {
        ea_file_transfer_chunked(c, a[0], a[1], a[2], a[3], a[4], a[5]).map(Some)
    });
}

fn adapt_open(c: &mut Cpu) {
    let a: [u32; 4] = [arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3)];
    guest_ret(c, |c| ea_file_open(c, a[0], a[1], a[2], a[3]).map(Some));
}

fn adapt_read(c: &mut Cpu) {
    let a: [u32; 5] = [arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3), arg(c, 4)];
    guest_ret(c, |c| {
        ea_file_read(c, a[0], a[1], a[2], a[3], a[4]).map(Some)
    });
}

fn adapt_close(c: &mut Cpu) {
    let a: [u32; 2] = [arg(c, 0), arg(c, 1)];
    guest_ret(c, |c| ea_file_close(c, a[0], a[1]).map(Some));
}

fn adapt_get_size(c: &mut Cpu) {
    let a: [u32; 2] = [arg(c, 0), arg(c, 1)];
    guest_ret(c, |c| ea_file_get_size(c, a[0], a[1]).map(Some));
}

fn adapt_mount_big(c: &mut Cpu) {
    let a: [u32; 4] = [arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3)];
    guest_ret(c, |c| {
        ea_file_mount_big(c, a[0], a[1], a[2], a[3]).map(Some)
    });
}

fn adapt_unmount_big(c: &mut Cpu) {
    let a: [u32; 2] = [arg(c, 0), arg(c, 1)];
    guest_ret(c, |c| ea_file_unmount_big(c, a[0], a[1]).map(Some));
}

fn adapt_exists(c: &mut Cpu) {
    let a: [u32; 2] = [arg(c, 0), arg(c, 1)];
    guest_ret(c, |c| ea_file_exists(c, a[0], a[1]).map(Some));
}

fn adapt_exists_default(c: &mut Cpu) {
    let name = arg(c, 0);
    guest_ret(c, |c| ea_file_exists_default(c, name).map(Some));
}

fn adapt_get_file_size_worker(c: &mut Cpu) {
    let a: [u32; 2] = [arg(c, 0), arg(c, 1)];
    guest_ret(c, |c| ea_file_get_file_size_worker(c, a[0], a[1]).map(Some));
}

fn adapt_get_file_size_ex(c: &mut Cpu) {
    let path = arg(c, 0);
    guest_ret(c, |c| ea_file_get_file_size_ex(c, path).map(Some));
}

fn adapt_get_file_size(c: &mut Cpu) {
    let path = arg(c, 0);
    guest_ret(c, |c| ea_file_get_file_size(c, path).map(Some));
}

// ---------------------------------------------------------------------------
// The load helpers, the unpacked-size readers, EAFile_PlatformInit, EAFile_ResolvePath and
// EAFile_PlatformWrite (`target/gate/native/n3/list-n3-w3-eafile.txt`). The file calls they make
// go by address, as the other functions of this unit do. The cache-line delay loops after a
// buffer is freed (`t0 += 0x40` to 4096) are not reproduced: native code charges no cycles.

const EA_FILE_READ: u32 = 0x003d_ec60;
#[cfg(test)]
const EA_FILE_LOAD_FILE: u32 = 0x003e_1908;
#[cfg(test)]
const EA_FILE_LOAD_FILE_GET_SIZE: u32 = 0x003e_1a70;
#[cfg(test)]
const EA_FILE_LOAD_FILE_INTO: u32 = 0x003e_1bb8;
const EA_FILE_LOAD_FILE_WORKER: u32 = 0x003e_1810;
const EA_FILE_LOAD_FILE_GET_SIZE_WORKER: u32 = 0x003e_1948;
const EA_FILE_LOAD_FILE_INTO_WORKER: u32 = 0x003e_1ad0;
const EA_FILE_LOAD_FILES_WORKER: u32 = 0x003e_1c00;
const EA_FILE_LOAD_BIG_HEADER_WORKER: u32 = 0x003e_1d68;
#[cfg(test)]
const EA_FILE_LOAD_DECOMPRESSED: u32 = 0x003e_2190;
#[cfg(test)]
const EA_FILE_LOAD_DECOMPRESSED_INTO: u32 = 0x003e_2310;
const REFPACK_UNPACK: u32 = 0x003b_4740;
const EAC_GET_UNPACKED_SIZE: u32 = 0x003b_4818;
#[cfg(test)]
const SCE_LSEEK: u32 = 0x0042_8168;
#[cfg(test)]
const SCE_WRITE: u32 = 0x0042_8600;

/// `SET_BOOT_PREFIX` (0x450c3c): the pointer to the `boot` device prefix `EAFile_ResolvePath`
/// matches (3 characters).
const SET_BOOT_PREFIX: u32 = 0x0045_0c3c;
/// File system in use (`SET_CURRENT`): 1 the disc, 2 the host.
const FS_DISC: u32 = 1;
const FS_HOST: u32 = 2;

/// The request word offsets of the load workers' frame.
const LREQ_PATH: u32 = 0;
const LREQ_FLAG: u32 = 0xc;
const LREQ_ARG: u32 = 0x10;
/// The size the get-size worker records.
const LREQ_SIZE: u32 = 8;

/// `EAFile_Open(path, 1, priority, &file)` with the handle word lent at the bottom of `frame`
/// bytes (the worker's old frame, where the fixtures fill it): the handle, read once right after
/// the call, or `None` when the open fails.
fn open_file(c: &mut Cpu, path: u32, priority: u32, frame: u32) -> Result<Option<u32>, Unwound> {
    lend(c, frame, |c, out| {
        if call_adapt_open(c, path, 1, priority, out)? == 0 {
            return Ok(None);
        }
        Ok(Some(rw(c, out)))
    })
}

/// Run `worker` through `EAFile_CallWithPriority` at the synchronous priority option, with the
/// request block `words` (offset, value) lent in `size` bytes (the old frame's size).
fn run_with_priority(
    c: &mut Cpu,
    size: u32,
    worker: u32,
    words: &[(u32, u32)],
) -> Result<u32, Unwound> {
    lend(c, size, |c, sp| {
        for &(off, v) in words {
            ww(c, sp + off, v);
        }
        let priority = rw(c, OPT_SYNC_PRIORITY);
        call_adapt_call_with_priority(c, worker, 0, priority, sp)
    })
}

/// `void *EAFile_LoadFileWorker(priority, request)`: `request` holds the path (+0) and the
/// allocator's third argument (+0x10). Open the file, allocate a buffer of its size, read it
/// whole and close it (at `priority - 1`); the buffer, 0 when the open or the allocation fails.
pub fn ea_file_load_file_worker(c: &mut Cpu, priority: u32, request: u32) -> Result<u32, Unwound> {
    let path = rw(c, request + LREQ_PATH);
    let Some(file) = open_file(c, path, priority, 0x50)? else {
        return Ok(0);
    };
    let inner = priority.wrapping_sub(1);
    let size = call_adapt_get_size(c, file, inner)?;
    let alloc = rw(c, OPT_ALLOC);
    let path = rw(c, request + LREQ_PATH);
    let tag = rw(c, request + LREQ_ARG);
    let buf = gcall(c, alloc, [path, size, tag])?;
    if buf == 0 {
        call_adapt_close(c, file, inner)?;
        return Ok(0);
    }
    gcall6(c, EA_FILE_READ, [file, 0, buf, size], inner, 0)?;
    call_adapt_close(c, file, inner)?;
    Ok(buf)
}

/// `void *EAFile_LoadFileEx(path, tag)`: [`ea_file_load_file_worker`] through the priority call,
/// request flag word set.
pub fn ea_file_load_file_ex(c: &mut Cpu, path: u32, tag: u32) -> Result<u32, Unwound> {
    run_with_priority(
        c,
        0x30,
        EA_FILE_LOAD_FILE_WORKER,
        &[(LREQ_PATH, path), (LREQ_ARG, tag), (LREQ_FLAG, 1)],
    )
}

/// `void *EAFile_LoadFile(path, tag)`: the same, request flag word clear.
pub fn ea_file_load_file(c: &mut Cpu, path: u32, tag: u32) -> Result<u32, Unwound> {
    run_with_priority(
        c,
        0x30,
        EA_FILE_LOAD_FILE_WORKER,
        &[(LREQ_PATH, path), (LREQ_ARG, tag), (LREQ_FLAG, 0)],
    )
}

/// `void *EAFile_LoadFileGetSizeWorker(priority, request)`: [`ea_file_load_file_worker`] that
/// also records the file's size in the request (+8).
pub fn ea_file_load_file_get_size_worker(
    c: &mut Cpu,
    priority: u32,
    request: u32,
) -> Result<u32, Unwound> {
    let path = rw(c, request + LREQ_PATH);
    let Some(file) = open_file(c, path, priority, 0x60)? else {
        return Ok(0);
    };
    let inner = priority.wrapping_sub(1);
    let size = call_adapt_get_size(c, file, inner)?;
    let alloc = rw(c, OPT_ALLOC);
    let path = rw(c, request + LREQ_PATH);
    let tag = rw(c, request + LREQ_ARG);
    let buf = gcall(c, alloc, [path, size, tag])?;
    if buf == 0 {
        call_adapt_close(c, file, inner)?;
        return Ok(0);
    }
    gcall6(c, EA_FILE_READ, [file, 0, buf, size], inner, 0)?;
    call_adapt_close(c, file, inner)?;
    ww(c, request + LREQ_SIZE, size);
    Ok(buf)
}

/// A file loaded into memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoadedFile {
    /// The buffer as the loader's whole register, 0 when the load failed.
    pub buffer: u64,
    /// The file's size. After a failed load the game leaves a stale word here: do not use it then.
    pub size: u32,
}

/// The get-size loads with the size stored at `size_out` (when not null).
fn load_get_size(
    c: &mut Cpu,
    path: u32,
    size_out: u32,
    tag: u32,
    flag: u32,
) -> Result<u32, Unwound> {
    let file = load_with_size(c, path, tag, flag)?;
    if size_out != 0 {
        ww(c, size_out, file.size);
    }
    Ok(file.buffer as u32)
}

/// Run the get-size worker and read back what it recorded.
fn load_with_size(c: &mut Cpu, path: u32, tag: u32, flag: u32) -> Result<LoadedFile, Unwound> {
    lend(c, 0x40, |c, sp| {
        ww(c, sp + LREQ_PATH, path);
        ww(c, sp + LREQ_ARG, tag);
        ww(c, sp + LREQ_FLAG, flag);
        let priority = rw(c, OPT_SYNC_PRIORITY);
        call_adapt_call_with_priority(c, EA_FILE_LOAD_FILE_GET_SIZE_WORKER, 0, priority, sp)?;
        let buffer = c.g[V0][0];
        let size = rw(c, sp + LREQ_SIZE);
        Ok(LoadedFile { buffer, size })
    })
}

/// `void *EAFile_LoadFileGetSizeEx(path, size_out, tag)`: flag word set.
pub fn ea_file_load_file_get_size_ex(
    c: &mut Cpu,
    path: u32,
    size_out: u32,
    tag: u32,
) -> Result<u32, Unwound> {
    load_get_size(c, path, size_out, tag, 1)
}

/// `void *EAFile_LoadFileGetSize(path, size_out, tag)`: flag word clear.
pub fn ea_file_load_file_get_size(
    c: &mut Cpu,
    path: u32,
    size_out: u32,
    tag: u32,
) -> Result<u32, Unwound> {
    load_get_size(c, path, size_out, tag, 0)
}

/// [`ea_file_load_file_get_size`] for typed callers: the size comes back by value.
pub fn ea_file_load_file_get_size_value(
    c: &mut Cpu,
    path: u32,
    tag: u32,
) -> Result<LoadedFile, Unwound> {
    load_with_size(c, path, tag, 0)
}

/// `int EAFile_LoadFileIntoWorker(priority, request)`: `request` holds the path (+0), the
/// buffer (+4) and the byte limit (+8, none when not positive). Open the file, read into the
/// buffer and close it; the read's result, 0 when the open fails.
pub fn ea_file_load_file_into_worker(
    c: &mut Cpu,
    priority: u32,
    request: u32,
) -> Result<u32, Unwound> {
    let mut bytes = rw(c, request + 8);
    if bytes as i32 <= 0 {
        bytes = 0x7fff_ffff;
    }
    let path = rw(c, request + LREQ_PATH);
    let Some(file) = open_file(c, path, priority, 0x50)? else {
        return Ok(0);
    };
    let inner = priority.wrapping_sub(1);
    let buffer = rw(c, request + 4);
    let read = gcall6(c, EA_FILE_READ, [file, 0, buffer, bytes], inner, 0)?;
    call_adapt_close(c, file, inner)?;
    Ok(read)
}

/// `int EAFile_LoadFileIntoEx(path, buffer, max)`: flag word set.
pub fn ea_file_load_file_into_ex(
    c: &mut Cpu,
    path: u32,
    buffer: u32,
    max: u32,
) -> Result<u32, Unwound> {
    run_with_priority(
        c,
        0x30,
        EA_FILE_LOAD_FILE_INTO_WORKER,
        &[
            (LREQ_PATH, path),
            (4, buffer),
            (8, max),
            (LREQ_FLAG, 1),
            (LREQ_ARG, 0),
        ],
    )
}

/// `int EAFile_LoadFileInto(path, buffer, max)`: flag word clear.
pub fn ea_file_load_file_into(
    c: &mut Cpu,
    path: u32,
    buffer: u32,
    max: u32,
) -> Result<u32, Unwound> {
    run_with_priority(
        c,
        0x30,
        EA_FILE_LOAD_FILE_INTO_WORKER,
        &[
            (LREQ_PATH, path),
            (4, buffer),
            (8, max),
            (LREQ_FLAG, 0),
            (LREQ_ARG, 0),
        ],
    )
}

/// `int EAFile_LoadFilesWorker(priority, request)`: `request` holds the count (+0), the path
/// array (+4), the result array (+8) and the tag (+0xc). Load every file (all of them, also after
/// a failure), store each buffer; 1 when every load gave a buffer.
pub fn ea_file_load_files_worker(
    c: &mut Cpu,
    _priority: u32,
    request: u32,
) -> Result<u32, Unwound> {
    let mut all = 1;
    if (rw(c, request) as i32) <= 0 {
        return Ok(all);
    }
    let mut i = 0u32;
    loop {
        let tag = rw(c, request + 0xc);
        let paths = rw(c, request + 4);
        let path = rw(c, paths.wrapping_add(4 * i));
        let buf = call_adapt_load_file(c, path, tag)?;
        let results = rw(c, request + 8);
        ww(c, results.wrapping_add(4 * i), buf);
        let results = rw(c, request + 8);
        if rw(c, results.wrapping_add(4 * i)) == 0 {
            all = 0;
        }
        i += 1;
        if (i as i32) >= rw(c, request) as i32 {
            return Ok(all);
        }
    }
}

/// The file-list loads: the worker's request and 1 when it reported success (0 for an empty
/// list, without queueing anything).
fn load_files(
    c: &mut Cpu,
    count: u32,
    paths: u32,
    results: u32,
    tag: u32,
    flag: u32,
) -> Result<u32, Unwound> {
    if (count as i32) <= 0 {
        return Ok(0);
    }
    let r = run_with_priority(
        c,
        0x30,
        EA_FILE_LOAD_FILES_WORKER,
        &[
            (0, count),
            (4, paths),
            (8, results),
            (0xc, tag),
            (0x10, flag),
        ],
    )?;
    Ok((r == 1) as u32)
}

/// `int EAFile_LoadFilesEx(count, paths, results, tag)`: flag word set.
pub fn ea_file_load_files_ex(
    c: &mut Cpu,
    count: u32,
    paths: u32,
    results: u32,
    tag: u32,
) -> Result<u32, Unwound> {
    load_files(c, count, paths, results, tag, 1)
}

/// `int EAFile_LoadFiles(count, paths, results, tag)`: flag word clear.
pub fn ea_file_load_files(
    c: &mut Cpu,
    count: u32,
    paths: u32,
    results: u32,
    tag: u32,
) -> Result<u32, Unwound> {
    load_files(c, count, paths, results, tag, 0)
}

/// `void *EAFile_LoadBigHeaderWorker(priority, request)`: `request` holds the path (+0) and the
/// allocator's third argument (+8). Open the file, read its first 0xa90 bytes into a buffer; when
/// it is a big file whose header is longer, move it into a header-sized buffer and read the
/// rest. The header buffer, 0 on any failure (the file is closed when it was opened).
pub fn ea_file_load_big_header_worker(
    c: &mut Cpu,
    priority: u32,
    request: u32,
) -> Result<u32, Unwound> {
    const FIRST: u32 = 0xa90;
    let path = rw(c, request + LREQ_PATH);
    let Some(file) = open_file(c, path, priority, 0x80)? else {
        return Ok(0);
    };
    let inner = priority.wrapping_sub(1);
    let alloc = rw(c, OPT_ALLOC);
    let path = rw(c, request + LREQ_PATH);
    let tag = rw(c, request + 8);
    let first = gcall(c, alloc, [path, FIRST, tag])?;
    if first == 0 {
        call_adapt_close(c, file, inner)?;
        return Ok(0);
    }
    gcall6(c, EA_FILE_READ, [file, 0, first, FIRST], inner, 0)?;
    let mut header = 0;
    if crate::ea_stream_file::call_get_type(c, first)? != 0 {
        let size = gcall(c, BIG_FILE_GET_HEADER_SIZE, [first])?;
        if (size as i32) < 2705 {
            header = first;
        } else {
            let alloc = rw(c, OPT_ALLOC);
            let path = rw(c, request + LREQ_PATH);
            let tag = rw(c, request + 8);
            let big = gcall(c, alloc, [path, size, tag])?;
            if big != 0 {
                ssx3_game_libc::mem::call_ea_mem_copy(c, big, first, FIRST)?;
                let free = rw(c, OPT_FREE);
                gcall(c, free, [first])?;
                gcall6(
                    c,
                    EA_FILE_READ,
                    [
                        file,
                        FIRST,
                        big.wrapping_add(FIRST),
                        size.wrapping_sub(FIRST),
                    ],
                    inner,
                    0,
                )?;
                header = big;
            }
        }
    }
    if header == 0 {
        let free = rw(c, OPT_FREE);
        gcall(c, free, [first])?;
    }
    call_adapt_close(c, file, inner)?;
    Ok(header)
}

/// `void *EAFile_LoadBigHeaderEx(path, tag)`: flag word set.
pub fn ea_file_load_big_header_ex(c: &mut Cpu, path: u32, tag: u32) -> Result<u32, Unwound> {
    run_with_priority(
        c,
        0x30,
        EA_FILE_LOAD_BIG_HEADER_WORKER,
        &[(LREQ_PATH, path), (8, tag), (LREQ_FLAG, 1)],
    )
}

/// `void *EAFile_LoadBigHeader(path, tag)`: flag word clear.
pub fn ea_file_load_big_header(c: &mut Cpu, path: u32, tag: u32) -> Result<u32, Unwound> {
    run_with_priority(
        c,
        0x30,
        EA_FILE_LOAD_BIG_HEADER_WORKER,
        &[(LREQ_PATH, path), (8, tag), (LREQ_FLAG, 0)],
    )
}

/// `u32 EAFile_GetUnpackedSize(path)`: load the first 0x80 bytes of the file and read the
/// unpacked size from them; 0 when the load fails.
pub fn ea_file_get_unpacked_size(c: &mut Cpu, path: u32) -> Result<u32, Unwound> {
    lend(c, 0x90, |c, sp| {
        if call_adapt_load_file_into(c, path, sp, 0x80)? == 0 {
            return Ok(0);
        }
        gcall(c, EAC_GET_UNPACKED_SIZE, [sp])
    })
}

/// `u32 EAFile_ReadUnpackedSize(path)`: the same without the null check.
pub fn ea_file_read_unpacked_size(c: &mut Cpu, path: u32) -> Result<u32, Unwound> {
    lend(c, 0x90, |c, sp| {
        call_adapt_load_file_into(c, path, sp, 0x80)?;
        gcall(c, EAC_GET_UNPACKED_SIZE, [sp])
    })
}

/// `void *EAFile_LoadDecompressed(path, tag)`: load the file; when it is RefPack data (its
/// unpacked size and the size read are both nonzero) unpack it into a buffer of the unpacked
/// size, else keep the buffer as loaded. 0 when the load, an allocation or the unpack fails.
pub fn ea_file_load_decompressed(c: &mut Cpu, path: u32, tag: u32) -> Result<u32, Unwound> {
    let (packed, size) = load_get_size_lent(c, path, tag ^ 0x100)?;
    if packed == 0 {
        return Ok(0);
    }
    let unpacked = gcall(c, EAC_GET_UNPACKED_SIZE, [packed])?;
    if size == 0 || unpacked == 0 {
        return Ok(packed);
    }
    // Copy the packed data into a fresh buffer, free the loaded one, unpack from the copy.
    let alloc = rw(c, OPT_ALLOC);
    let copy = gcall(c, alloc, [path, size, tag ^ 0x100])?;
    if copy == 0 {
        let free = rw(c, OPT_FREE);
        gcall(c, free, [packed])?;
        return Ok(0);
    }
    ssx3_game_libc::mem::call_ea_mem_copy(c, copy, packed, size)?;
    let free = rw(c, OPT_FREE);
    gcall(c, free, [packed])?;
    let alloc = rw(c, OPT_ALLOC);
    let mut out = gcall(c, alloc, [path, unpacked, tag])?;
    if out != 0 && gcall(c, REFPACK_UNPACK, [copy, out])? == 0 {
        let free = rw(c, OPT_FREE);
        gcall(c, free, [out])?;
        out = 0;
    }
    let free = rw(c, OPT_FREE);
    gcall(c, free, [copy])?;
    Ok(out)
}

/// `EAFile_LoadFileGetSize(path, &size, tag)` with the size word lent at the bottom of the
/// decompressing loaders' old frame (0x90 bytes, where the fixtures fill it): the buffer and the
/// size, read once right after the call (stale when the load failed).
fn load_get_size_lent(c: &mut Cpu, path: u32, tag: u32) -> Result<(u32, u32), Unwound> {
    lend(c, 0x90, |c, out| {
        let buf = call_adapt_load_file_get_size(c, path, out, tag)?;
        Ok((buf, rw(c, out)))
    })
}

/// `void *EAFile_LoadDecompressedThunk(path, tag)`: a forwarding wrapper (its registers pass
/// through; `a2` and `a3` are not arguments of the callee).
pub fn ea_file_load_decompressed_thunk(c: &mut Cpu, path: u32, tag: u32) -> Result<u32, Unwound> {
    call_adapt_load_decompressed(c, path, tag)
}

/// `u32 EAFile_LoadDecompressedInto(path, dst, max)`: [`ea_file_load_decompressed`] into the
/// caller's buffer: the bytes copied (at most `max` when positive), 0 on failure.
pub fn ea_file_load_decompressed_into(
    c: &mut Cpu,
    path: u32,
    dst: u32,
    max: u32,
) -> Result<u32, Unwound> {
    let (mut buf, mut size) = load_get_size_lent(c, path, 0x100)?;
    if buf == 0 {
        return Ok(0);
    }
    let unpacked = gcall(c, EAC_GET_UNPACKED_SIZE, [buf])? as i32;
    if size as i32 > 0 && unpacked > 0 {
        let alloc = rw(c, OPT_ALLOC);
        let mut out = gcall(c, alloc, [path, unpacked as u32, 0x100])?;
        if out != 0 && gcall(c, REFPACK_UNPACK, [buf, out])? == 0 {
            let free = rw(c, OPT_FREE);
            gcall(c, free, [out])?;
            out = 0;
        }
        let free = rw(c, OPT_FREE);
        gcall(c, free, [buf])?;
        if out == 0 {
            return Ok(0);
        }
        size = unpacked as u32;
        buf = out;
    }
    if (max as i32) > 0 && (max as i32) < size as i32 {
        size = max;
    }
    ssx3_game_libc::mem::call_ea_mem_copy(c, dst, buf, size)?;
    let free = rw(c, OPT_FREE);
    gcall(c, free, [buf])?;
    Ok(size)
}

/// `void *EAFile_LoadDecompressedIntoThunk(path, dst, max)`: a forwarding wrapper.
pub fn ea_file_load_decompressed_into_thunk(
    c: &mut Cpu,
    path: u32,
    dst: u32,
    max: u32,
) -> Result<u32, Unwound> {
    call_adapt_load_decompressed_into(c, path, dst, max)
}

// ---------------------------------------------------------------------------
// EAFile_PlatformInit (0x3e3020), EAFile_ResolvePath (0x3e3098), EAFile_PlatformWrite (0x3e3478).

/// `void EAFile_PlatformInit(_, use_disc)`: register the host read service on the timer
/// callbacks, mark the host available (bit 1) and, with `use_disc`, the disc too (bit 0) and
/// make the disc the file system in use (else the host).
pub fn ea_file_platform_init(c: &mut Cpu, _unused: u32, use_disc: u32) -> Result<(), Unwound> {
    ww(c, SET_AVAILABLE, 0);
    crate::ealib::call_adapt_timer_add_callback(c, EA_FILE_HOST_READ_SERVICE, 0, 0)?;
    let available = rw(c, SET_AVAILABLE);
    if use_disc == 0 {
        ww(c, SET_AVAILABLE, available | 2);
        ww(c, SET_CURRENT, FS_HOST);
    } else {
        ww(c, SET_AVAILABLE, available | 3);
        ww(c, SET_CURRENT, FS_DISC);
    }
    Ok(())
}

const EA_FILE_HOST_READ_SERVICE: u32 = 0x003e_33b0;

/// The byte at `a`.
fn byte(c: &mut Cpu, a: u32) -> u8 {
    c.lbu(a) as u8
}

/// `void EAFile_ResolvePath(src, dst, kind_out)` (`FILEDEV_resolvename`): split an optional
/// device prefix off `src` (`boot` prefix: the disc; the host device name: the host; another
/// `x:` prefix is rejected when the disc is in use or the second character is not `:`, leaving
/// `dst` empty and `kind_out` untouched), join the device name (host), the current directory (a
/// path not starting with `\`, `/` or `~`) and the rest into `dst` with `\` turned into `/`, and
/// store the file system kind at `kind_out` (when not null).
pub fn ea_file_resolve_path(c: &mut Cpu, src: u32, dst: u32, kind_out: u32) -> Result<(), Unwound> {
    let mut src = src;
    c.sb(dst, 0);
    let mut kind = rw(c, SET_CURRENT);
    if crate::ealib::call_adapt_strchr(c, src, 0x3a)? != 0 {
        let device = rw(c, SET_DEVICE);
        let n = ssx3_game_lib::memory::call_strlen_a(c, device)?;
        let boot = rw(c, SET_BOOT_PREFIX);
        if gcall(c, STRNCMP, [src, boot, 3])? == 0 {
            kind = FS_DISC;
            src = src.wrapping_add(3);
        } else {
            let device = rw(c, SET_DEVICE);
            if gcall(c, STRNCMP, [src, device, n])? == 0 {
                src = src.wrapping_add(n);
                kind = FS_HOST;
            } else {
                if rw(c, SET_CURRENT) == FS_DISC {
                    return Ok(());
                }
                if byte(c, src.wrapping_add(2)) != b':' {
                    return Ok(());
                }
            }
        }
    }
    if kind == FS_HOST {
        let device = rw(c, SET_DEVICE);
        crate::string::call_strcat(c, dst, device)?;
    }
    if !matches!(byte(c, src), b'\\' | b'/' | b'~') {
        crate::string::call_strcat(c, dst, CURRENT_DIR)?;
    }
    crate::string::call_strcat(c, dst, src)?;
    let mut p = dst;
    while byte(c, p) != 0 {
        if byte(c, p) == b'\\' {
            c.sb(p, b'/' as u64);
        }
        p = p.wrapping_add(1);
    }
    if kind_out != 0 {
        ww(c, kind_out, kind);
    }
    Ok(())
}

/// `int EAFile_PlatformWrite(fd, buffer, offset, bytes)` (`FILEDEV_write`): seek the host file
/// (`fd` without its file system byte) to `offset`, write `bytes` of `buffer`, complete the
/// request with success; always 0.
pub fn ea_file_platform_write(
    c: &mut Cpu,
    fd: u32,
    buffer: u32,
    offset: u32,
    bytes: u32,
) -> Result<u32, Unwound> {
    let host = fd & 0x00ff_ffff;
    crate::fs::call_sce_lseek(c, host, offset, 0)?;
    crate::fs::call_sce_write(c, host, buffer, bytes)?;
    call_adapt_complete_request(c, 1)?;
    Ok(0)
}

// ---------------------------------------------------------------------------
// Register adapters of this list.

fn adapt_load_file_worker(c: &mut Cpu) {
    let a: [u32; 2] = [arg(c, 0), arg(c, 1)];
    guest_ret(c, |c| ea_file_load_file_worker(c, a[0], a[1]).map(Some));
}

fn adapt_load_file_ex(c: &mut Cpu) {
    let a: [u32; 2] = [arg(c, 0), arg(c, 1)];
    guest_ret(c, |c| ea_file_load_file_ex(c, a[0], a[1]).map(Some));
}

fn adapt_load_file(c: &mut Cpu) {
    let a: [u32; 2] = [arg(c, 0), arg(c, 1)];
    guest_ret(c, |c| ea_file_load_file(c, a[0], a[1]).map(Some));
}

fn adapt_load_file_get_size_worker(c: &mut Cpu) {
    let a: [u32; 2] = [arg(c, 0), arg(c, 1)];
    guest_ret(c, |c| {
        ea_file_load_file_get_size_worker(c, a[0], a[1]).map(Some)
    });
}

fn adapt_load_file_get_size_ex(c: &mut Cpu) {
    let a: [u32; 3] = [arg(c, 0), arg(c, 1), arg(c, 2)];
    guest_ret(c, |c| {
        ea_file_load_file_get_size_ex(c, a[0], a[1], a[2]).map(Some)
    });
}

fn adapt_load_file_get_size(c: &mut Cpu) {
    let a: [u32; 3] = [arg(c, 0), arg(c, 1), arg(c, 2)];
    guest_ret(c, |c| {
        ea_file_load_file_get_size(c, a[0], a[1], a[2]).map(Some)
    });
}

fn adapt_load_file_into_worker(c: &mut Cpu) {
    let a: [u32; 2] = [arg(c, 0), arg(c, 1)];
    guest_ret(c, |c| {
        ea_file_load_file_into_worker(c, a[0], a[1]).map(Some)
    });
}

fn adapt_load_file_into_ex(c: &mut Cpu) {
    let a: [u32; 3] = [arg(c, 0), arg(c, 1), arg(c, 2)];
    guest_ret(c, |c| {
        ea_file_load_file_into_ex(c, a[0], a[1], a[2]).map(Some)
    });
}

fn adapt_load_file_into(c: &mut Cpu) {
    let a: [u32; 3] = [arg(c, 0), arg(c, 1), arg(c, 2)];
    guest_ret(c, |c| ea_file_load_file_into(c, a[0], a[1], a[2]).map(Some));
}

fn adapt_load_files_worker(c: &mut Cpu) {
    let a: [u32; 2] = [arg(c, 0), arg(c, 1)];
    guest_ret(c, |c| ea_file_load_files_worker(c, a[0], a[1]).map(Some));
}

fn adapt_load_files_ex(c: &mut Cpu) {
    let a: [u32; 4] = [arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3)];
    guest_ret(c, |c| {
        ea_file_load_files_ex(c, a[0], a[1], a[2], a[3]).map(Some)
    });
}

fn adapt_load_files(c: &mut Cpu) {
    let a: [u32; 4] = [arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3)];
    guest_ret(c, |c| {
        ea_file_load_files(c, a[0], a[1], a[2], a[3]).map(Some)
    });
}

fn adapt_load_big_header_worker(c: &mut Cpu) {
    let a: [u32; 2] = [arg(c, 0), arg(c, 1)];
    guest_ret(c, |c| {
        ea_file_load_big_header_worker(c, a[0], a[1]).map(Some)
    });
}

fn adapt_load_big_header_ex(c: &mut Cpu) {
    let a: [u32; 2] = [arg(c, 0), arg(c, 1)];
    guest_ret(c, |c| ea_file_load_big_header_ex(c, a[0], a[1]).map(Some));
}

fn adapt_load_big_header(c: &mut Cpu) {
    let a: [u32; 2] = [arg(c, 0), arg(c, 1)];
    guest_ret(c, |c| ea_file_load_big_header(c, a[0], a[1]).map(Some));
}

fn adapt_get_unpacked_size(c: &mut Cpu) {
    let path = arg(c, 0);
    guest_ret(c, |c| ea_file_get_unpacked_size(c, path).map(Some));
}

fn adapt_read_unpacked_size(c: &mut Cpu) {
    let path = arg(c, 0);
    guest_ret(c, |c| ea_file_read_unpacked_size(c, path).map(Some));
}

fn adapt_load_decompressed(c: &mut Cpu) {
    let a: [u32; 2] = [arg(c, 0), arg(c, 1)];
    guest_ret(c, |c| ea_file_load_decompressed(c, a[0], a[1]).map(Some));
}

fn adapt_load_decompressed_thunk(c: &mut Cpu) {
    let a: [u32; 2] = [arg(c, 0), arg(c, 1)];
    guest_ret(c, |c| {
        ea_file_load_decompressed_thunk(c, a[0], a[1]).map(Some)
    });
}

fn adapt_load_decompressed_into(c: &mut Cpu) {
    let a: [u32; 3] = [arg(c, 0), arg(c, 1), arg(c, 2)];
    guest_ret(c, |c| {
        ea_file_load_decompressed_into(c, a[0], a[1], a[2]).map(Some)
    });
}

fn adapt_load_decompressed_into_thunk(c: &mut Cpu) {
    let a: [u32; 3] = [arg(c, 0), arg(c, 1), arg(c, 2)];
    guest_ret(c, |c| {
        ea_file_load_decompressed_into_thunk(c, a[0], a[1], a[2]).map(Some)
    });
}

fn adapt_platform_init(c: &mut Cpu) {
    let a: [u32; 2] = [arg(c, 0), arg(c, 1)];
    guest_ret(c, |c| ea_file_platform_init(c, a[0], a[1]).map(|_| None));
}

fn adapt_resolve_path(c: &mut Cpu) {
    let a: [u32; 3] = [arg(c, 0), arg(c, 1), arg(c, 2)];
    guest_ret(c, |c| {
        ea_file_resolve_path(c, a[0], a[1], a[2]).map(|_| None)
    });
}

fn adapt_platform_write(c: &mut Cpu) {
    let a: [u32; 4] = [arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3)];
    guest_ret(c, |c| {
        ea_file_platform_write(c, a[0], a[1], a[2], a[3]).map(Some)
    });
}

// ---------------------------------------------------------------------------
// The CD directory table, the host file service and the small platform functions
// (`target/gate/native/n3/list-n3-w4-eafile.txt`).

const QSORT: u32 = 0x0041_8ef8;
const BSEARCH: u32 = 0x0041_87e8;
#[cfg(test)]
const EA_FILE_HASH_NAME: u32 = 0x003e_36f8;
const EA_FILE_CD_COMPARE_HASH: u32 = 0x003e_3968;
#[cfg(test)]
const EA_FILE_CD_LOOKUP: u32 = 0x003e_4508;
#[cfg(test)]
const EA_FILE_CD_GET_ENTRY: u32 = 0x003e_48d8;
#[cfg(test)]
const EA_FILE_PARSE_BIG_PATH: u32 = 0x003d_e4d0;
#[cfg(test)]
const EA_FILE_RESOLVE_PATH: u32 = 0x003e_3098;
/// `EAFile_QueueWrite`, the chunk function of `EAFile_Write`.
const EA_FILE_QUEUE_WRITE: u32 = 0x003d_d720;

/// How often `EAFile_CdCompareHash` found two equal hashes (`qsort` found a collision).
const HASH_COLLISIONS: u32 = 0x0051_ed80;
/// The pending host read (`{pending, fd, buffer, offset, bytes}` at `CD - 0x20`), and the host
/// file position the service keeps (`{fd, offset}` at `0x450c40` and `0x450c4c`).
const HOST_REQ: u32 = CD - 0x20;
const HOST_FD: u32 = 0x0045_0c40;
const HOST_POS: u32 = 0x0045_0c4c;
/// Request word `+0x28`: the completion handler.
const OP_CALLBACK: u32 = 0x28;

/// `u32 EAFile_PlatformGetLsn(drive_fd)` (0x3e3538): the first sector of the disc file behind
/// `drive_fd` (device 1, from the CD table; the directory entry's `lba` word), else 0.
pub fn ea_file_platform_get_lsn(c: &mut Cpu, drive_fd: u32) -> Result<u32, Unwound> {
    if (drive_fd as i32) >> 24 != 1 {
        return Ok(0);
    }
    // The `lba` word, lent at the bottom of the old 0x20-byte frame (where the fixtures fill it).
    lend(c, 0x20, |c, lba| {
        call_adapt_cd_get_entry(c, drive_fd & 0x00ff_ffff, 0, 0, lba)?;
        Ok(rw(c, lba))
    })
}

/// `void EAFile_DelayTicks(ticks)` (0x3e35b0): wait `ticks` alarm ticks (one tick is a scanline,
/// a 16-bit count). The clock advances by that time and the events that fall due on the way
/// are delivered; the caller does not block.
pub fn ea_file_delay_ticks(c: &mut Cpu, ticks: u32) {
    pass_scanlines(c, ticks & 0xffff);
}

/// `u32 EAFile_HashName(name, seed)` (0x3e36f8): `h = h * 33 + byte` (signed bytes) from the
/// last byte of `name` to the first, starting at `seed`. An empty name still takes the byte
/// before it (the loop tests after its first round).
pub fn ea_file_hash_name(c: &mut Cpu, name: u32, seed: u32) -> Result<u32, Unwound> {
    let len = ssx3_game_lib::memory::call_strlen_a(c, name)?;
    let mut p = name.wrapping_add(len).wrapping_sub(1);
    let mut h = seed;
    loop {
        let byte = c.lb(p) as u32;
        p = p.wrapping_sub(1);
        h = (h << 5).wrapping_add(h).wrapping_add(byte);
        if p < name {
            return Ok(h);
        }
    }
}

/// `u32 EAFile_CdBuildHashTable(src, dst, n, seed)` (0x3e39a8): hash the `n` source names
/// (stride 0x108) into `dst` (hash, two words, and the name when the name length setting is
/// positive), sort by hash, and redo it with a new seed (`seed * 101 + 7`) while two hashes
/// collide; returns the seed used.
pub fn ea_file_cd_build_hash_table(
    c: &mut Cpu,
    src: u32,
    dst: u32,
    n: u32,
    seed: u32,
) -> Result<u32, Unwound> {
    let mut seed = seed;
    loop {
        let mut entry = dst;
        let mut name = src;
        if (n as i32) > 0 {
            for _ in 0..n {
                let hash = call_adapt_hash_name(c, name, seed)?;
                ww(c, entry, hash);
                let lba = rw(c, name + 0x100);
                ww(c, entry + 4, lba);
                let size = rw(c, name + 0x104);
                ww(c, entry + 8, size);
                if (rw(c, SET_NAMELEN) as i32) > 0 {
                    ssx3_game_libc::mem::call_strcpy(c, entry + 0xc, name)?;
                }
                let stride = rw(c, SET_NAMELEN).wrapping_add(0xc);
                name = name.wrapping_add(0x108);
                entry = entry.wrapping_add(stride);
            }
        }
        ww(c, HASH_COLLISIONS, 0);
        let size = rw(c, SET_NAMELEN).wrapping_add(0xc);
        gcall(c, QSORT, [dst, n, size, EA_FILE_CD_COMPARE_HASH])?;
        let collisions = rw(c, HASH_COLLISIONS);
        if collisions == 0 {
            return Ok(seed);
        }
        seed = seed.wrapping_mul(0x65).wrapping_add(7);
    }
}

/// `u32 EAFile_CdRemount()` (0x3e4000): remount the disc when the read failed (flag bits 1 and
/// 2 both set; they are cleared first). Returns 0.
pub fn ea_file_cd_remount(c: &mut Cpu) -> Result<u32, Unwound> {
    let flags = rw(c, CD_FLAGS);
    if flags & 6 == 6 {
        ww(c, CD_FLAGS, flags & !6);
        call_adapt_cd_mount_disc(c)?;
    }
    Ok(0)
}

/// `u32 EAFile_CdLookup(name, _, u32 *index)` (0x3e4508): normalise `name` (a leading `/`,
/// upper case, `\` as `/`), hash it and binary-search the sorted entry table; stores the 1-based
/// index (0 when absent) and returns 1 on a hit, else 0.
pub fn ea_file_cd_lookup(
    c: &mut Cpu,
    name: u32,
    _unused: u32,
    index_out: u32,
) -> Result<u32, Unwound> {
    let index = cd_lookup_result(c, name)?;
    ww(c, index_out, index.unwrap_or(0));
    Ok(index.is_some() as u32)
}

fn cd_lookup_result(c: &mut Cpu, name: u32) -> Result<Option<u32>, Unwound> {
    // The lent block holds the normalised path (0x100 bytes) and the hash key behind it.
    lend(c, 0x160, |c, sp| {
        let key = sp + 0x100;
        c.sb(sp, b'/' as u64);
        let mut dst = sp + 1;
        let mut p = if c.lb(name) as u32 == 0x2f {
            name.wrapping_add(1)
        } else {
            name
        };
        if c.lb(p) != 0 {
            loop {
                let ch = c.lb(p) as u32;
                let out = if ch == 0x5c {
                    0x2f
                } else if c.lbu(ch.wrapping_add(CTYPE_TABLE)) & 2 != 0 {
                    ch.wrapping_sub(0x20)
                } else {
                    ch
                };
                c.sb(dst, out as u64);
                p = p.wrapping_add(1);
                dst = dst.wrapping_add(1);
                if c.lb(p) == 0 {
                    break;
                }
            }
        }
        c.sb(dst, 0);
        let seed = rw(c, CD_SORTED);
        let hash = call_adapt_hash_name(c, sp, seed)?;
        ww(c, key, hash);
        let size = rw(c, SET_NAMELEN).wrapping_add(0xc);
        let base = rw(c, CD_FILES);
        let count = rw(c, CD_COUNT);
        let found = gcall_wide(
            c,
            BSEARCH,
            [key, base, count, size, EA_FILE_CD_COMPARE_HASH, 0],
        )?;
        if found == 0 {
            return Ok(None);
        }
        let base = rw(c, CD_FILES);
        let size = rw(c, SET_NAMELEN).wrapping_add(0xc);
        let index = if size == 0 {
            0xffff_ffff
        } else {
            (found as u32).wrapping_sub(base) / size
        };
        Ok(Some(index.wrapping_add(1)))
    })
}

/// The address of the table entry `index` (1-based): `CD_FILES + (index - 1) * (namelen + 0xc)`.
fn cd_entry(c: &mut Cpu, index: u32) -> u32 {
    let stride = rw(c, SET_NAMELEN).wrapping_add(0xc);
    let table = rw(c, CD_FILES);
    table.wrapping_add(index.wrapping_sub(1).wrapping_mul(stride))
}

/// `u32 EAFile_CdGetEntry(index, name_out, size_out, lba_out)` (0x3e48d8): the fields of the
/// table entry `index` (1-based): the name copied to `name_out`, the size and the first sector
/// to the other two (each when not null); returns the size.
pub fn ea_file_cd_get_entry(
    c: &mut Cpu,
    index: u32,
    name_out: u32,
    size_out: u32,
    lba_out: u32,
) -> Result<u32, Unwound> {
    let entry = cd_entry(c, index);
    if name_out != 0 {
        let namelen = rw(c, SET_NAMELEN);
        gcall(c, STRNCPY, [name_out, entry + 0xc, namelen])?;
    }
    if size_out != 0 {
        let size = rw(c, entry + 8);
        ww(c, size_out, size);
    }
    if lba_out != 0 {
        let lba = rw(c, entry + 4);
        ww(c, lba_out, lba);
    }
    Ok(rw(c, entry + 8))
}

/// `entry *EAFile_CdFindEntry(name)` (0x3e4968): the table entry for `name`
/// (`EAFile_CdLookup`), or 0 when absent.
pub fn ea_file_cd_find_entry(c: &mut Cpu, name: u32) -> Result<u32, Unwound> {
    Ok(match cd_lookup_result(c, name)? {
        Some(index) => cd_entry(c, index),
        None => 0,
    })
}

/// `int EAFile_PathExists(const char *path)` (0x317f38): whether the file system knows `path`
/// (`EAFile_ParseBigPath` answers 1).
pub fn ea_file_path_exists(c: &mut Cpu, path: u32) -> Result<u32, Unwound> {
    Ok(parse_big_path_result(c, path, 1, |_, _| {})?.is_some() as u32)
}

/// `int EAFile_GetPathSizeChecked(const char *path)` (0x317f60): the size of `path` as
/// `EAFile_ParseBigPath` reports it, or 0 when it does not answer 1.
pub fn ea_file_get_path_size_checked(c: &mut Cpu, path: u32) -> Result<u32, Unwound> {
    Ok(parse_big_path_result(c, path, 1, |_, _| {})?.unwrap_or(0))
}

/// `int EAFile_GetPathSize(const char *path)` (0x317f98): the size of `path` as
/// `EAFile_ParseBigPath` reports it, with no answer check (0 when it wrote nothing).
pub fn ea_file_get_path_size(c: &mut Cpu, path: u32) -> Result<u32, Unwound> {
    Ok(parse_big_path_result(c, path, 1, |_, _| {})?.unwrap_or(0))
}

/// `void EAFile_EmptyStub(void)` (0x317fc0).
pub fn ea_file_empty_stub() {}

/// `void EAFile_EmptyStub_Wrapper(void)` (0x317fc8): calls the empty stub.
pub fn ea_file_empty_stub_wrapper(c: &mut Cpu) -> Result<(), Unwound> {
    call_adapt_empty_stub(c)?;
    Ok(())
}

/// `int EAFile_Write(file, offset, buffer, bytes, priority)` (0x3dec80): a chunked transfer with
/// `EAFile_QueueWrite` as the chunk function.
pub fn ea_file_write(
    c: &mut Cpu,
    file: u32,
    offset: u32,
    buffer: u32,
    bytes: u32,
    priority: u32,
) -> Result<u32, Unwound> {
    gcall6(
        c,
        EA_FILE_TRANSFER_CHUNKED,
        [file, offset, buffer, bytes],
        priority,
        EA_FILE_QUEUE_WRITE,
    )
}

/// `int EAFile_CdCompareHash(const u32 *a, const u32 *b)` (0x3e3968): compare two file-name
/// hashes (unsigned; -1, 1, or 0 when equal). Equal hashes count a collision.
pub fn ea_file_cd_compare_hash(c: &mut Cpu, a: u32, b: u32) -> u32 {
    let x = c.lwu(a) as u32;
    let y = c.lwu(b) as u32;
    if x < y {
        return u32::MAX;
    }
    if x > y {
        return 1;
    }
    let n = rw(c, HASH_COLLISIONS).wrapping_add(1);
    ww(c, HASH_COLLISIONS, n);
    0
}

/// `char *EAFile_CdReset(void)` (0x3e3618): (re)read the CD sector at the current LBA into the
/// sector buffer and return it. Retries up to ten times on drive errors (a delay between polls);
/// when the budget is used up it re-initialises the drive (`sceCdInit(0)`, `sceCdMmode`) and
/// starts over.
pub fn ea_file_cd_reset(c: &mut Cpu) -> Result<u32, Unwound> {
    let mut tries = 10u32;
    loop {
        if tries == 0 {
            tries = 10;
            crate::cdvd::call_cd_init(c, 0)?;
            let mmode = rw(c, SET_MMODE);
            crate::cdvd::call_cd_mmode(c, mmode)?;
        }
        crate::cdvd::call_cd_disk_ready(c, 0)?;
        let left = tries - 1;
        loop {
            let lba = rw(c, CD_LBA);
            if crate::cdvd::call_cd_read(c, lba, 1, SECTOR_BUFFER, CD_MODE)? != 0 {
                break;
            }
            delay(c, 0x1e0)?;
        }
        loop {
            let busy = crate::cdvd::call_cd_sync(c, 1)?;
            delay(c, 0x1e0)?;
            if busy == 0 {
                break;
            }
        }
        if crate::cdvd::call_cd_get_error(c)? == 0 {
            return Ok(SECTOR_BUFFER);
        }
        tries = left;
    }
}

/// `void EAFile_CdScanDir(int lba, int sectors)` (0x3e3758): walk the ISO9660 directory at
/// `lba` (`sectors` sectors long), appending every file to the file table (`DIR_ENTRIES + n *
/// 0x108`: path, LBA, size; count at `DIR_COUNT`) and recursing into subdirectories with the
/// sector buffer and the path saved around the call. The name buffer (0x10 bytes) and the saved
/// path behind it share the lent block as they shared the frame.
pub fn ea_file_cd_scan_dir(c: &mut Cpu, lba: u32, sectors: u32) -> Result<(), Unwound> {
    lend(c, 0x9c0, |c, sp| {
        let saved_path = sp + 0x10;
        let saved_sector = sp + 0x110;
        let mut left = sectors.wrapping_sub(1);
        let saved_lba = rw(c, CD_LBA);
        ww(c, CD_LBA, lba);
        let sector = call_adapt_cd_reset(c)?;
        // Skip the "." and ".." records.
        let mut rec = sector.wrapping_add(c.lb(sector) as u32);
        rec = rec.wrapping_add(c.lb(rec) as u32);
        loop {
            while c.lb(rec) != 0 {
                let flags = c.lbu(rec + 0x19) as u32;
                let name_len = c.lb(rec + 0x20) as u32;
                if flags & 2 != 0 {
                    // A directory: scan it with the path and the sector saved.
                    ssx3_game_lib::memory::call_memcpy_a(c, sp, rec + 0x21, name_len)?;
                    c.sb(sp.wrapping_add(name_len), b'/' as u64);
                    c.sb(sp.wrapping_add(name_len).wrapping_add(1), 0);
                    ssx3_game_libc::mem::call_strcpy(c, saved_path, DIR_PATH)?;
                    crate::string::call_strcat(c, DIR_PATH, sp)?;
                    ssx3_game_libc::mem::call_ea_mem_copy(c, saved_sector, SECTOR_BUFFER, 0x800)?;
                    let lba = ulw(c, rec + 2);
                    let size = ulw(c, rec + 0xa);
                    call_adapt_cd_scan_dir(c, lba, size.wrapping_add(0x7ff) >> 11)?;
                    ssx3_game_libc::mem::call_ea_mem_copy(c, SECTOR_BUFFER, saved_sector, 0x800)?;
                    ssx3_game_libc::mem::call_strcpy(c, DIR_PATH, saved_path)?;
                } else {
                    // A file: its name without the ";1" (and a trailing dot) after the path.
                    ssx3_game_libc::mem::call_ea_mem_copy(
                        c,
                        sp,
                        rec + 0x21,
                        name_len.wrapping_sub(2),
                    )?;
                    c.sb(sp.wrapping_add(name_len).wrapping_sub(2), 0);
                    let dot = sp.wrapping_add(name_len).wrapping_sub(3);
                    if c.lb(dot) == b'.' as u64 {
                        c.sb(dot, 0);
                    }
                    let count = rw(c, DIR_COUNT);
                    let entries = rw(c, DIR_ENTRIES);
                    let entry = entries.wrapping_add(count.wrapping_mul(0x108));
                    ssx3_game_libc::mem::call_strcpy(c, entry, DIR_PATH)?;
                    crate::string::call_strcat(c, entry, sp)?;
                    let lba = ulw(c, rec + 2);
                    ww(c, entry + 0x100, lba);
                    let count = rw(c, DIR_COUNT).wrapping_add(1);
                    let size = ulw(c, rec + 0xa);
                    ww(c, entry + 0x104, size);
                    ww(c, DIR_COUNT, count);
                }
                rec = rec.wrapping_add(c.lb(rec) as u32);
            }
            if left == 0 {
                break;
            }
            left = left.wrapping_sub(1);
            let next = rw(c, CD_LBA).wrapping_add(1);
            ww(c, CD_LBA, next);
            rec = call_adapt_cd_reset(c)?;
        }
        ww(c, CD_LBA, saved_lba);
        Ok(())
    })
}

/// `void EAFile_Shutdown(void)` (0x3dcde0): shut the EA file system down: shut the CD layer
/// down, free every mounted archive's header and close its file, destroy the request mutex
/// and clear the manager, then free the manager's memory.
pub fn ea_file_shutdown(c: &mut Cpu) -> Result<(), Unwound> {
    call_adapt_cd_shutdown(c)?;
    let mut big = rw(c, FS_BIGLIST);
    if big != 0 {
        loop {
            let free = rw(c, OPT_FREE);
            let header = rw(c, big + BIG_HEADER);
            gcall(c, free, [header])?;
            let handle = rw(c, big + BIG_HANDLE);
            let file = rw(c, handle);
            call_adapt_close(c, file, 0)?;
            big = rw(c, big + BIG_NEXT);
            if big == 0 {
                break;
            }
        }
    }
    call_adapt_mutex_destroy(c, FS_MUTEX)?;
    crate::ea_mem_zero::call_mem_zero(c, FS, 0x38)?;
    let memory = rw(c, FS_MEM);
    if memory != 0 {
        let free = rw(c, OPT_FREE);
        gcall(c, free, [memory])?;
        ww(c, FS_MEM, 0);
    }
    Ok(())
}

/// Open the host file `path` (the device name put in front when missing) and write `len` bytes
/// of `buf` to it in blocks of 0x1000. With `check`, a failed write ends it at once (the file
/// stays open) and a failed close is a failure; without, only the open decides. 1 when
/// the file was opened (and with `check` written and closed), else 0.
fn host_write(c: &mut Cpu, path: u32, buf: u32, len: u32, check: bool) -> Result<u32, Unwound> {
    // The full path, lent in the old 0x150-byte frame (the compiled buffer's size).
    let fd = lend(c, 0x150, |c, full| {
        c.sb(full, 0);
        let device = rw(c, SET_DEVICE);
        let n = ssx3_game_lib::memory::call_strlen_a(c, device)?;
        let device = rw(c, SET_DEVICE);
        if gcall(c, STRNCMP, [path, device, n])? != 0 {
            let device = rw(c, SET_DEVICE);
            ssx3_game_libc::mem::call_strcpy(c, full, device)?;
        }
        crate::string::call_strcat(c, full, path)?;
        crate::fs::call_sce_open(c, full, 0x602, 0)
    })?;
    if (fd as i32) < 0 {
        return Ok(0);
    }
    let mut left = len as i32;
    let mut at = buf;
    loop {
        let written = if left < 0x1001 {
            let r = crate::fs::call_sce_write(c, fd, at, left as u32)?;
            left = 0;
            r
        } else {
            let r = crate::fs::call_sce_write(c, fd, at, 0x1000)?;
            left = left.wrapping_sub(0x1000);
            r
        };
        if check && (written as i32) < 0 {
            return Ok(0);
        }
        if left <= 0 {
            break;
        }
        at = at.wrapping_add(0x1000);
    }
    let closed = crate::fs::call_sce_close(c, fd)?;
    if check && (closed as i32) < 0 {
        return Ok(0);
    }
    Ok(1)
}

/// `int EAFile_HostWriteFile(const char *path, const void *buf, unsigned len)` (0x3e1f48):
/// write `len` bytes of `buf` to the host file `path`, without per-write error checks. 1 when
/// the file opened, else 0.
pub fn ea_file_host_write_file(c: &mut Cpu, path: u32, buf: u32, len: u32) -> Result<u32, Unwound> {
    host_write(c, path, buf, len, false)
}

/// `int EAFile_HostWriteFileChecked(const char *path, const void *buf, unsigned len)`
/// (0x3e2030): as [`ea_file_host_write_file`], checking every `sceWrite` and the close.
pub fn ea_file_host_write_file_checked(
    c: &mut Cpu,
    path: u32,
    buf: u32,
    len: u32,
) -> Result<u32, Unwound> {
    host_write(c, path, buf, len, true)
}

/// `void EAFile_CompleteRequest(ok)` (0x3de420): complete the request being executed: count it,
/// store its status (-1 cancelled, 1 `ok`, else -2), clear the executing slot, call its
/// completion handler `(request word, status, user data)`, and when nothing else is counted
/// service the queue.
pub fn ea_file_complete_request(c: &mut Cpu, ok: u32) -> Result<(), Unwound> {
    let count = rw(c, FS_PAUSED).wrapping_add(1);
    let req = rw(c, FS_EXEC);
    ww(c, FS_PAUSED, count);
    if req == 0 {
        return Ok(());
    }
    let status = if rw(c, req + OP_CANCELLED) != 0 {
        0xffff_ffff
    } else if ok != 0 {
        1
    } else {
        0xffff_fffe
    };
    ww(c, req + OP_STATUS, status);
    ww(c, FS_EXEC, 0);
    let handler = rw(c, req + OP_CALLBACK);
    if handler != 0 {
        let user = rw(c, req + OP_USERDATA);
        let word = rw(c, req);
        let status = rw(c, req + OP_STATUS);
        gcall(c, handler, [word, status, user])?;
    }
    let count = rw(c, FS_PAUSED).wrapping_sub(1);
    ww(c, FS_PAUSED, count);
    if rw(c, FS_PAUSED) == 0 {
        call_adapt_service_queue(c, 0)?;
    }
    Ok(())
}

/// `int EAFile_PlatformOpen(const char *path, int flags, u32 *handle)` (0x3e3208): resolve the
/// path to a device; device 1 (the disc) looks it up in the CD table (`*handle` = the index
/// tagged with device 1 in the top byte), device 2 (the host) opens it with the mode the low
/// flag bits select (`*handle` = the descriptor tagged with 2; a failed open stores 0; flags
/// that select no mode store -1). 1 when a handle was stored, else 0; other devices 0 and
/// `*handle` untouched.
pub fn ea_file_platform_open(
    c: &mut Cpu,
    path: u32,
    flags: u32,
    handle: u32,
) -> Result<u32, Unwound> {
    // The lent block holds the resolved path (0x100 bytes) and the device word behind it.
    lend(c, 0x140, |c, sp| {
        let kind_at = sp + 0x100;
        call_adapt_resolve_path(c, path, sp, kind_at)?;
        let kind = rw(c, kind_at);
        if kind == FS_DISC {
            if call_adapt_cd_lookup(c, sp, flags, handle)? == 0 {
                return Ok(0);
            }
            let index = rw(c, handle);
            ww(c, handle, 0x0100_0000 | index);
            return Ok(1);
        }
        if kind != FS_HOST {
            return Ok(0);
        }
        let mode = match flags & 7 {
            1 => 1,
            0 => 0x103,
            2 => 0x203,
            6 => 0x603,
            _ => {
                ww(c, handle, 0xffff_ffff);
                return Ok(0);
            }
        };
        let fd = crate::fs::call_sce_open(c, sp, mode, 0)?;
        ww(c, handle, fd);
        if (fd as i32) < 0 {
            ww(c, handle, 0);
            return Ok(0);
        }
        ww(c, handle, fd | (kind << 24));
        Ok(1)
    })
}

/// `int EAFile_PlatformGetSize(u32 handle)` (0x3e34e8): the size of the file behind `handle`
/// (device in the top byte): device 1 asks the CD table, any other seeks to its end.
pub fn ea_file_platform_get_size(c: &mut Cpu, handle: u32) -> Result<u32, Unwound> {
    let device = (handle as i32) >> 24;
    let id = handle & 0x00ff_ffff;
    if device == 1 {
        call_adapt_cd_get_entry(c, id, 0, 0, 0)
    } else {
        crate::fs::call_sce_lseek(c, id, 0, 2)
    }
}

/// `int EAFile_PlatformClose(u32 handle)` (0x3e32f8): close the host file behind `handle`
/// (device 2) and forget it as the file the read service is positioned in. Always 0.
pub fn ea_file_platform_close(c: &mut Cpu, handle: u32) -> Result<u32, Unwound> {
    let device = (handle as i32) >> 24;
    let fd = handle & 0x00ff_ffff;
    if device == 2 {
        crate::fs::call_sce_close(c, fd)?;
        if rw(c, HOST_FD) == fd {
            ww(c, HOST_FD, 0xffff_ffff);
        }
    }
    Ok(0)
}

/// `int EAFile_HostReadService(void)` (0x3e33b0): the timer callback that serves the pending
/// host read (`HOST_REQ`): seek when the file or the position is not where the last read left
/// it, read, remember the new position and complete the request (success when everything was
/// read). Returns 0.
pub fn ea_file_host_read_service(c: &mut Cpu) -> Result<u32, Unwound> {
    if rw(c, HOST_REQ) == 0 {
        return Ok(0);
    }
    let mut seek = rw(c, HOST_FD) != rw(c, HOST_REQ + 4);
    if !seek {
        seek = rw(c, HOST_POS) != rw(c, HOST_REQ + 0xc);
    }
    if seek {
        let fd = rw(c, HOST_REQ + 4);
        let offset = rw(c, HOST_REQ + 0xc);
        crate::fs::call_sce_lseek(c, fd, offset, 0)?;
    }
    let fd = rw(c, HOST_REQ + 4);
    let buffer = rw(c, HOST_REQ + 8);
    let bytes = rw(c, HOST_REQ + 0x10);
    let got = crate::fs::call_sce_read(c, fd, buffer, bytes)?;
    let bytes = rw(c, HOST_REQ + 0x10);
    let fd = rw(c, HOST_REQ + 4);
    let offset = rw(c, HOST_REQ + 0xc);
    let ok = (got == bytes) as u32;
    ww(c, HOST_FD, fd);
    let bytes = rw(c, HOST_REQ + 0x10);
    ww(c, HOST_REQ, 0);
    ww(c, HOST_POS, offset.wrapping_add(bytes));
    call_adapt_complete_request(c, ok)?;
    Ok(0)
}

// ---------------------------------------------------------------------------
// Register adapters of this list.

fn adapt_platform_get_lsn(c: &mut Cpu) {
    let a = arg(c, 0);
    guest_ret(c, |c| ea_file_platform_get_lsn(c, a).map(Some));
}

fn adapt_delay_ticks(c: &mut Cpu) {
    adapt(c, adapt_delay_ticks_entry)
}

fn adapt_delay_ticks_entry(c: &mut Cpu, a: &Args) -> Done {
    let ticks = a.w(0);
    ea_file_delay_ticks(c, ticks);
    Ok(Out::VOID)
}

fn adapt_hash_name(c: &mut Cpu) {
    let a: [u32; 2] = [arg(c, 0), arg(c, 1)];
    guest_ret(c, |c| ea_file_hash_name(c, a[0], a[1]).map(Some));
}

fn adapt_cd_build_hash_table(c: &mut Cpu) {
    let a: [u32; 4] = [arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3)];
    guest_ret(c, |c| {
        ea_file_cd_build_hash_table(c, a[0], a[1], a[2], a[3]).map(Some)
    });
}

fn adapt_cd_remount(c: &mut Cpu) {
    guest_ret(c, |c| ea_file_cd_remount(c).map(Some));
}

fn adapt_cd_lookup(c: &mut Cpu) {
    let a: [u32; 3] = [arg(c, 0), arg(c, 1), arg(c, 2)];
    guest_ret(c, |c| ea_file_cd_lookup(c, a[0], a[1], a[2]).map(Some));
}

fn adapt_cd_get_entry(c: &mut Cpu) {
    let a: [u32; 4] = [arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3)];
    guest_ret(c, |c| {
        ea_file_cd_get_entry(c, a[0], a[1], a[2], a[3]).map(Some)
    });
}

fn adapt_cd_find_entry(c: &mut Cpu) {
    let a = arg(c, 0);
    guest_ret(c, |c| ea_file_cd_find_entry(c, a).map(Some));
}

fn adapt_path_exists(c: &mut Cpu) {
    let a = arg(c, 0);
    guest_ret(c, |c| ea_file_path_exists(c, a).map(Some));
}

fn adapt_get_path_size_checked(c: &mut Cpu) {
    let a = arg(c, 0);
    guest_ret(c, |c| ea_file_get_path_size_checked(c, a).map(Some));
}

fn adapt_get_path_size(c: &mut Cpu) {
    let a = arg(c, 0);
    guest_ret(c, |c| ea_file_get_path_size(c, a).map(Some));
}

fn adapt_empty_stub(c: &mut Cpu) {
    ea_file_empty_stub();
    ret(c);
}

fn adapt_empty_stub_wrapper(c: &mut Cpu) {
    guest_ret(c, |c| ea_file_empty_stub_wrapper(c).map(|_| None));
}

fn adapt_write(c: &mut Cpu) {
    let a: [u32; 5] = [arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3), arg(c, 4)];
    guest_ret(c, |c| {
        ea_file_write(c, a[0], a[1], a[2], a[3], a[4]).map(Some)
    });
}

fn adapt_cd_reset(c: &mut Cpu) {
    guest_ret(c, |c| ea_file_cd_reset(c).map(Some));
}

fn adapt_cd_scan_dir(c: &mut Cpu) {
    let a: [u32; 2] = [arg(c, 0), arg(c, 1)];
    guest_ret(c, |c| ea_file_cd_scan_dir(c, a[0], a[1]).map(|_| None));
}

fn adapt_cd_compare_hash(c: &mut Cpu) {
    adapt(c, adapt_cd_compare_hash_entry)
}

fn adapt_cd_compare_hash_entry(c: &mut Cpu, args: &Args) -> Done {
    let a: [u32; 2] = [args.w(0), args.w(1)];
    Ok(Out::word(ea_file_cd_compare_hash(c, a[0], a[1])))
}

fn adapt_shutdown(c: &mut Cpu) {
    guest_ret(c, |c| ea_file_shutdown(c).map(|_| None));
}

fn adapt_host_write_file(c: &mut Cpu) {
    let a: [u32; 3] = [arg(c, 0), arg(c, 1), arg(c, 2)];
    guest_ret(c, |c| {
        ea_file_host_write_file(c, a[0], a[1], a[2]).map(Some)
    });
}

fn adapt_host_write_file_checked(c: &mut Cpu) {
    let a: [u32; 3] = [arg(c, 0), arg(c, 1), arg(c, 2)];
    guest_ret(c, |c| {
        ea_file_host_write_file_checked(c, a[0], a[1], a[2]).map(Some)
    });
}

fn adapt_complete_request(c: &mut Cpu) {
    let a = arg(c, 0);
    guest_ret(c, |c| ea_file_complete_request(c, a).map(|_| None));
}

fn adapt_platform_open(c: &mut Cpu) {
    let a: [u32; 3] = [arg(c, 0), arg(c, 1), arg(c, 2)];
    guest_ret(c, |c| ea_file_platform_open(c, a[0], a[1], a[2]).map(Some));
}

fn adapt_platform_close(c: &mut Cpu) {
    let a = arg(c, 0);
    guest_ret(c, |c| ea_file_platform_close(c, a).map(Some));
}

fn adapt_host_read_service(c: &mut Cpu) {
    guest_ret(c, |c| ea_file_host_read_service(c).map(Some));
}

fn adapt_platform_get_size(c: &mut Cpu) {
    let a = arg(c, 0);
    guest_ret(c, |c| ea_file_platform_get_size(c, a).map(Some));
}

// ---------------------------------------------------------------------------
// Tests: the boundary oracle against the generated bodies (`--features ee-reference`).

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map};
    use crate::difftest::{DATA, Rng, SP};

    // -- gated fakes of the register-level callees -------------------------------------------
    //
    // Every callee of these functions is faked while the gate word holds the magic (the
    // function table and the override slots reach the fake from both the old and the typed
    // side); with the gate off the fakes run the body they replaced. A fake logs its call (the
    // boundary oracle compares it) and answers from a per-callee script (`[count, next,
    // values...]`, cycled) or, without one, the oracle's call-index hash.

    const GATE: u32 = DATA + 0xa_0000;
    const MAGIC: u32 = 0x6561_f11e;
    /// Nonzero: `StartThread` is dropped (the thread is inert and not started).
    const INERT: u32 = GATE + 4;
    const SCRIPTS: u32 = GATE + 0x100;

    fn script_slot(addr: u32) -> u32 {
        match addr {
            SCE_CD_INIT => 0,
            SCE_CD_GET_DISK_TYPE => 1,
            SCE_CD_READ => 2,
            SCE_CD_SYNC => 3,
            SCE_CD_GET_ERROR => 4,
            STRNCMP => 5,
            EA_FILE_CD_RESET => 6,
            STRLEN => 7,
            EA_TIMER_GET_TICK_RATE => 8,
            _ => 9,
        }
    }

    /// Give callee `addr` the results `vals` (cycled).
    fn script(c: &mut Cpu, addr: u32, vals: &[u32]) {
        let base = SCRIPTS + script_slot(addr) * 0x40;
        c.bus.write32(base, vals.len() as u32);
        c.bus.write32(base + 4, 0);
        for (i, v) in vals.iter().enumerate() {
            c.bus.write32(base + 8 + 4 * i as u32, *v);
        }
    }

    fn fake_call(c: &mut Cpu, addr: u32) {
        let ra = c.g[RA][0] as u32;
        if addr == 0x0042_48e8 {
            // The guarded `EnableIntc(10)` of `EATimer_Init`: not compared, the typed side asks
            // the machine for the tick (`Hooks::tick_timer`) instead of unmasking INTC 10.
            c.pc = ra;
            return;
        }
        if addr == 0x0042_3a80 {
            // `AddIntcHandler(10, EATimer_Rcnt1Handler, 0)` of `EATimer_Init`: not compared (the
            // kernel handler is gone); it answers the "installed" mark the typed side stores.
            c.g[V0][0] = TIMER_INSTALLED as u64;
            c.pc = ra;
            return;
        }
        fakes::fake(c, addr, ra);
        let base = SCRIPTS + script_slot(addr) * 0x40;
        let n = c.bus.read32(base);
        if n != 0 {
            let i = c.bus.read32(base + 4);
            c.bus.write32(base + 4, i.wrapping_add(1));
            let v = c.bus.read32(base + 8 + 4 * (i % n));
            c.g[V0][0] = sx(v);
        }
    }

    fn gated<const A: u32>(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c);
        }
        fake_call(c, A)
    }

    macro_rules! hook_all {
        ($(($addr:literal, $slot:path)),* $(,)?) => {
            fn hook_all() {
                $( fakes::hook(ssx3_game_base::ports::named(stringify!($slot)), gated::<$addr>); )*
            }
        };
    }

    hook_all! {
        (0x0040_1718, ssx3_ee::s15::OVERRIDE_00401718),
        (0x0040_2450, ssx3_ee::s15::OVERRIDE_00402450),
        (0x0040_1bf0, ssx3_ee::s15::OVERRIDE_00401BF0),
        (0x0040_2268, ssx3_ee::s15::OVERRIDE_00402268),
        (0x0040_1fd8, ssx3_ee::s15::OVERRIDE_00401FD8),
        (0x0040_0a78, ssx3_ee::s15::OVERRIDE_00400A78),
        (0x0040_08a0, ssx3_ee::s15::OVERRIDE_004008A0),
        (0x0040_1df8, ssx3_ee::s15::OVERRIDE_00401DF8),
        (0x0040_13e8, ssx3_ee::s15::OVERRIDE_004013E8),
        (0x0040_2300, ssx3_ee::s15::OVERRIDE_00402300),
        (0x0041_66f4, ssx3_ee::s15::OVERRIDE_004166F4),
        (0x0041_6810, ssx3_ee::s15::OVERRIDE_00416810),
        (0x0041_62d0, ssx3_ee::s15::OVERRIDE_004162D0),
        (0x0041_6b18, ssx3_ee::s15::OVERRIDE_00416B18),
        (0x0042_48e8, ssx3_ee::s15::OVERRIDE_004248E8),
        (0x0042_3a80, ssx3_ee::s15::OVERRIDE_00423A80),
        (0x003e_3618, ssx3_ee::s14::OVERRIDE_003E3618),
        (0x003e_3758, ssx3_ee::s14::OVERRIDE_003E3758),
        (0x003e_39a8, ssx3_ee::s14::OVERRIDE_003E39A8),
        (0x003e_57f8, ssx3_ee::s14::OVERRIDE_003E57F8),
        (0x003e_58c8, ssx3_ee::s14::OVERRIDE_003E58C8),
        (0x003e_6448, ssx3_ee::s14::OVERRIDE_003E6448),
        (0x003e_6220, ssx3_ee::s14::OVERRIDE_003E6220),
        (0x003e_6574, ssx3_ee::s14::OVERRIDE_003E6574),
        (0x003d_e420, ssx3_ee::s14::OVERRIDE_003DE420),
        (0x003e_35b0, ssx3_ee::s14::OVERRIDE_003E35B0),
        (0x003e_5698, ssx3_ee::s14::OVERRIDE_003E5698),
        (0x003e_56e0, ssx3_ee::s14::OVERRIDE_003E56E0),
        (0x003e_5008, ssx3_ee::s14::OVERRIDE_003E5008),
        (0x003e_52b0, ssx3_ee::s14::OVERRIDE_003E52B0),
        (0x003e_6690, ssx3_ee::s14::OVERRIDE_003E6690),
        (0x003e_4a30, ssx3_ee::s14::OVERRIDE_003E4A30),
    }

    /// The old body's kernel calls as the typed side makes them: [`fakes::kernel_map`], with
    /// thread teardown and sleeps dropped, an alarm set as the delay that replaced it, the
    /// interrupt-context rotate dropped, and (with [`INERT`]) `StartThread` dropped.
    fn map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        let t = r[0] as u32;
        match fakes::stub_name(t) {
            Some("StartThread") if c.bus.read32(INERT) != 0 => return Map::Drop(0),
            Some(
                "DeleteThread" | "TerminateThread" | "SleepThread" | "WakeupThread"
                | "ExitDeleteThread",
            ) => return Map::Drop(0),
            _ => {}
        }
        if (0x0042_3b20..0x0042_3b40).contains(&t) {
            // SetAlarm(hsyncs, ...): the delay of `hsyncs`.
            return Map::As([EA_FILE_DELAY_TICKS as u64, r[1], 0, 0, 0, r[5], r[6]]);
        }
        if (0x0042_4ce8..0x0042_4cf8).contains(&t) {
            return Map::Drop(0);
        }
        fakes::kernel_map(c, r)
    }

    /// A test machine with the fakes hooked and open, no scripts, threads started.
    fn base(c: &mut Cpu, seed: u32, salt: u64, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, salt, 0);
        hook_all();
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(INERT, 0);
        for slot in 0..10 {
            c.bus.write32(SCRIPTS + slot * 0x40, 0);
        }
        c.pc = entry;
        r
    }

    fn put(c: &mut Cpu, a: u32, bytes: &[u8]) {
        for (i, b) in bytes.iter().enumerate() {
            c.bus.write8(a + i as u32, *b);
        }
    }

    // -- EAFile_CdSignal, EAFile_AlarmHandler ------------------------------------------------

    /// The semaphore signal is dropped (the old body's `iSignalSema` is not compared).
    #[test]
    fn cd_signal_matches() {
        fakes::boundary_mapped(
            adapt_cd_signal,
            16,
            &|c, seed| {
                base(c, seed, 0x3e3ad8, 0x003e_3ad8);
                c.bus.write32(CD + 0xc, seed + 1);
            },
            map,
            &[],
        );
    }

    /// The alarm handler: the semaphore signal is dropped, interrupts get enabled.
    #[test]
    fn alarm_handler_matches() {
        fakes::boundary_mapped(
            adapt_alarm_handler,
            16,
            &|c, seed| {
                base(c, seed, 0x3e3588, 0x003e_3588);
                c.g[A2][0] = (seed + 5) as u64;
            },
            map,
            &[],
        );
    }

    // -- EAFile_CdIssueRead -------------------------------------------------------------------

    /// Branches: flag bit 0 off/on (the destination or the sector buffer), a read accepted on
    /// the first, second or third try (delays and syncs between), three refusals (the failed
    /// flags). Flags with other bits set.
    #[test]
    fn cd_issue_read_matches() {
        fakes::boundary_mapped(
            adapt_cd_issue_read,
            96,
            &|c, seed| {
                let mut r = base(c, seed, 0x3e3b00, 0x003e_3b00);
                let flags = [0u32, 1, 2, 6, 3][(seed % 5) as usize];
                c.bus.write32(CD_FLAGS, flags);
                c.bus.write32(R_LBA, r.next_u32() % 0x1000);
                c.bus.write32(R_NSECT, 1 + r.next_u32() % 4);
                c.bus.write32(R_BUF, DATA + 0x4000);
                c.bus.write32(CD_SECTOR, DATA + 0x6000);
                let k = (seed / 5 % 4) as usize;
                let mut reads = vec![0; k.min(3)];
                if k < 3 {
                    reads.push(1);
                }
                script(c, SCE_CD_READ, &reads);
            },
            map,
            &[],
        );
    }

    // -- EAFile_CdShutdown --------------------------------------------------------------------

    /// The sync task and the callback removed, the thread and semaphore deletes dropped, the CD
    /// shut down.
    #[test]
    fn cd_shutdown_matches() {
        fakes::boundary_mapped(
            adapt_cd_shutdown,
            16,
            &|c, seed| {
                base(c, seed, 0x3e44b0, 0x003e_44b0);
                c.bus.write32(CD_TID, 0x10 + seed);
                c.bus.write32(CD_SEMA, 0x20 + seed);
            },
            map,
            &[],
        );
    }

    // -- EAFile_CdRead ------------------------------------------------------------------------

    /// Branches: offset 0, a sector boundary, unaligned and negative; counts under a sector,
    /// a sector, many sectors and past the file's end; a 64-byte aligned destination or not;
    /// the first sector cached (the copy: nothing left and completion, more to read with each
    /// of the three plans) or not (the signal tail).
    #[test]
    fn cd_read_matches() {
        const OFFSETS: [i32; 6] = [0, 0x800, 0x1234, 0x7ff, -5, 0x3ff0];
        const COUNTS: [i32; 6] = [0x10, 0x7ff, 0x800, 0x2345, 0x9000, 0x1800];
        fakes::boundary_mapped(
            adapt_cd_read,
            432,
            &|c, seed| {
                let mut r = base(c, seed, 0x3e4648, 0x003e_4648);
                let offset = OFFSETS[(seed % 6) as usize];
                let count = COUNTS[(seed / 6 % 6) as usize];
                let aligned_buf = seed / 36 % 2 == 0;
                let cached = seed / 72 % 3 != 0;
                let file = 1 + seed / 216 % 2;
                let table = DATA + 0x2000;
                let stride = 0x10 + r.next_u32() % 0x10;
                c.bus.write32(SET_NAMELEN, stride - 0xc);
                c.bus.write32(CD_FILES, table);
                let lba = 100 + 50 * file;
                c.bus.write32(table + stride * (file - 1) + 4, lba);
                c.bus.write32(
                    table + stride * (file - 1) + 8,
                    0x4000 + r.next_u32() % 0x2000,
                );
                let first = (if offset >= 0 { offset } else { offset + 0x7ff }) >> 11;
                c.bus.write32(
                    CD_CACHED,
                    if cached {
                        lba + first as u32
                    } else {
                        r.next_u32()
                    },
                );
                c.bus.write32(CD_SECTOR, DATA + 0x6_0000);
                c.bus.write32(CD_FLAGS, [0, 1, 2, 7][(seed % 4) as usize]);
                for w in 0..8 {
                    c.bus.write32(CD_READ + 4 * w, 0x5a5a_0000 + w);
                }
                c.g[A0][0] = file as u64;
                c.g[A1][0] = (DATA + 0x4000 + if aligned_buf { 0 } else { 4 }) as u64;
                c.g[A2][0] = sx(offset as u32);
                c.g[A3][0] = sx(count as u32);
            },
            map,
            &[],
        );
    }

    // -- EAFile_CdMountDisc -------------------------------------------------------------------

    /// Branches: the drive opening at once or after refusals (both `sceCdInit` modes), reads
    /// refused and accepted, syncs busy and idle, the first read's error (retry with the
    /// longer delay), no sectors to re-read, sectors re-read through the sector buffer or to
    /// the destination (flag bit 0), a read error in the middle (the long delay).
    #[test]
    fn cd_mount_disc_matches() {
        const INITS: [&[u32]; 3] = [&[1], &[0, 0, 1, 1], &[0, 1, 1]];
        // Mostly zeros, so the outer retry (`GetError != 0`) ends within a few rounds whatever
        // the cycle's alignment with the calls of each round.
        const ERRORS: [&[u32]; 5] = [
            &[0],
            &[1, 0, 0, 0, 0, 0, 0, 0, 0],
            &[0, 1, 0, 0, 0, 0, 0, 0, 0],
            &[1, 1, 0, 0, 0, 0, 0, 0, 0],
            &[0, 0, 1, 0, 0, 0, 0, 0, 0],
        ];
        fakes::boundary_mapped(
            adapt_cd_mount_disc,
            180,
            &|c, seed| {
                let mut r = base(c, seed, 0x3e3d78, 0x003e_3d78);
                script(c, SCE_CD_INIT, INITS[(seed % 3) as usize]);
                script(c, SCE_CD_GET_ERROR, ERRORS[(seed / 3 % 5) as usize]);
                script(
                    c,
                    SCE_CD_READ,
                    if seed / 15 % 2 == 0 {
                        &[1][..]
                    } else {
                        &[0, 1][..]
                    },
                );
                script(
                    c,
                    SCE_CD_SYNC,
                    if seed / 30 % 2 == 0 {
                        &[0][..]
                    } else {
                        &[1, 0][..]
                    },
                );
                c.bus.write32(CD_FLAGS, (seed / 60) % 2);
                c.bus.write32(CD_SECTOR, DATA + 0x6000);
                c.bus.write32(SET_MMODE, r.next_u32());
                // The copy of the read in progress (the copy callee is a fake: the frame holds
                // what the fixture put there).
                let req = SP - 0xd0;
                let nsect = [0u32, 1, 3][(seed / 60 % 3) as usize];
                put(c, req, &[0; 0x18]);
                c.bus.write32(req + 0xc, 0x1000 + r.next_u32() % 0x100);
                c.bus.write32(req + 0x10, nsect);
                c.bus.write32(req + 0x14, DATA + 0x4000);
                c.bus.write32(req, 0x1800);
            },
            map,
            &[],
        );
    }

    // -- EAFile_CdInit ------------------------------------------------------------------------

    /// Branches (by seed): the drive not initialising; a disc of another type, type 0x12, type
    /// 0x14 on the second ask; the built-in file list (backslashes in paths, an empty list, a
    /// list longer than the table) or the disc's own root directory (an empty root name, a
    /// named root found at its third record or not found before the sector's end). The thread,
    /// semaphore and their id words are not compared.
    #[test]
    fn cd_init_matches() {
        fakes::boundary_mapped(
            adapt_cd_init,
            288,
            &|c, seed| {
                let mut r = base(c, seed, 0x3e4040, 0x003e_4040);
                c.bus.write32(INERT, 1);
                let kind = seed % 12;
                script(c, SCE_CD_INIT, if kind == 0 { &[0][..] } else { &[1][..] });
                script(
                    c,
                    SCE_CD_GET_DISK_TYPE,
                    match kind {
                        1 => &[1, 2],
                        3 => &[1, 0x14],
                        _ => &[0x12, 0],
                    },
                );
                script(c, STRLEN, &[3, 5, 4]);
                let builtin = kind % 2 == 0;
                let n = [0x20u32, 0x1, 0x3, 0x40][(seed / 12 % 4) as usize];
                c.bus.write32(SET_NAMELEN, 0x10 + seed / 3 % 0x10);
                c.bus.write32(OPT_MALLOC, fakes::FAKE);
                c.bus.write32(OPT_FREE, fakes::FAKE + 0x10);
                c.bus.write32(DIR_SEED, r.next_u32());
                c.bus.write32(DIR_ENTRIES, DATA + 0x3000);
                c.bus.write32(DIR_COUNT, 0);
                c.bus.write32(SET_MMODE, 2);
                // The built-in list: {name, lba, size, path} x3, ended by an empty name.
                let list = DATA + 0x5000;
                let names = DATA + 0x6000;
                put(c, names, b"ABC.DAT;1\0DEF.DAT;1\0GHI;1\0\0");
                let live = if seed / 48 % 4 == 3 { 0 } else { 3 };
                for i in 0..3u32 {
                    let e = list + 0x10 * i;
                    let at = if i < live {
                        names + 10 * i
                    } else {
                        names + 0x30
                    };
                    c.bus.write32(e, at);
                    c.bus.write32(e + 4, 100 + i);
                    c.bus.write32(e + 8, 0x1000 * (i + 1));
                    c.bus.write32(e + 0xc, DATA + 0x6200);
                }
                c.bus.write32(list + 0x30, names + 0x30);
                c.bus.write32(OPT_BUILTIN, if builtin { list } else { 0 });
                // The path buffer in the frame holds backslashes (the copy callee is a fake).
                let frame = SP - 0x1210;
                put(c, frame + 0x1050, b"a\\b\\c\0");
                // The disc: the root name and the records of the sector buffer (the third is
                // at the sector's end, the scan leaves it when a record length passes it).
                let root = DATA + 0x7000;
                put(c, root, b"ROOT\0");
                c.bus.write32(
                    SET_ROOT,
                    if seed / 24 % 2 == 0 {
                        root
                    } else {
                        DATA + 0x7100
                    },
                );
                let pvd = DATA + 0x8000;
                for w in 0..0x40 {
                    c.bus.write32(pvd + 4 * w, r.next_u32());
                }
                let record = SECTOR_BUFFER + 0x780;
                put(c, record, &[0x40]);
                put(c, record + 0x40, &[0x40]);
                put(c, SECTOR_BUFFER + 0x800, &[0x7f]);
                script(c, EA_FILE_CD_RESET, &[pvd, record]);
                script(
                    c,
                    STRNCMP,
                    if seed / 96 % 2 == 0 {
                        &[1, 1, 0][..]
                    } else {
                        &[1][..]
                    },
                );
                c.g[A0][0] = n as u64;
                c.g[A1][0] = (DATA + 0x2000) as u64;
            },
            map,
            &[CD_TID..CD_TID + 8, SP - 0x1210..SP - 0x11b0],
        );
    }

    // -- EAMutex_Init, EAMutex_Destroy --------------------------------------------------------

    fn mutex_skip() -> Vec<std::ops::Range<u32>> {
        (0..8)
            .map(|k| DATA + 0x10c + 0x10 * k..DATA + 0x110 + 0x10 * k)
            .collect()
    }

    fn mutex_setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = base(c, seed, entry as u64, entry);
        c.g[A0][0] = (DATA + 0x100 + 0x10 * (seed % 8)) as u64;
        for i in 0..4 {
            c.bus.write32(DATA + 0x100 + 4 * i, r.next_u32());
        }
    }

    /// The counters cleared; the semaphore creation and its id word are gone (the word is not
    /// compared).
    #[test]
    fn mutex_init_matches() {
        fakes::boundary_mapped(
            adapt_mutex_init,
            32,
            &|c, seed| mutex_setup(c, seed, 0x003e_5698),
            map,
            &mutex_skip(),
        );
    }

    /// The semaphore deletion is dropped.
    #[test]
    fn mutex_destroy_matches() {
        fakes::boundary_mapped(
            adapt_mutex_destroy,
            32,
            &|c, seed| mutex_setup(c, seed, 0x003e_56e0),
            map,
            &mutex_skip(),
        );
    }

    // -- EAThread_InitMain, EAThread_Shutdown -------------------------------------------------

    /// The record words (id 1: `GetThreadId` answers 1 in the map), the library mutex created.
    #[test]
    fn thread_init_main_matches() {
        fakes::boundary_mapped(
            adapt_thread_init_main,
            16,
            &|c, seed| {
                base(c, seed, 0x3e5018, 0x003e_5018);
            },
            map,
            &[],
        );
    }

    /// The library mutex destroyed, the record cleared.
    #[test]
    fn thread_shutdown_matches() {
        fakes::boundary_mapped(
            adapt_thread_shutdown,
            16,
            &|c, seed| {
                base(c, seed, 0x3e5068, 0x003e_5068);
            },
            map,
            &[],
        );
    }

    // -- EAThread_Create ----------------------------------------------------------------------

    const PRIORITY_ARMS: [u32; 7] = [
        0x003e_5108,
        0x003e_5110,
        0x003e_5118,
        0x003e_5138,
        0x003e_5120,
        0x003e_5128,
        0x003e_5130,
    ];

    /// Every priority code (below 0x61, the table's seven arms, above 0x67): the job starts with
    /// the entry, the start parameter, the game's `gp` and the top of its stack; the record gets
    /// the signature (its id word is not compared: the job's id is another number than the
    /// kernel's). The creation failing is not reachable: the map answers a thread id.
    #[test]
    fn thread_create_matches() {
        fakes::boundary_mapped(
            adapt_thread_create,
            80,
            &|c, seed| {
                let mut r = base(c, seed, 0x3e50c8, 0x003e_50c8);
                for (i, w) in PRIORITY_ARMS.iter().enumerate() {
                    c.bus.write32(0x0049_5e00 + 4 * i as u32, *w);
                }
                c.bus.write32(DATA + 0x400, r.next_u32());
                c.bus.write32(DATA + 0x404, r.next_u32());
                c.g[A0][0] = (DATA + 0x400) as u64;
                c.g[A1][0] = (0x0010_0000 + 0x10 * (seed % 7)) as u64;
                c.g[A2][0] = (DATA + 0x500 + seed) as u64;
                c.g[A3][0] = (DATA + 0x10_0000) as u64;
                c.g[T0][0] = 0x4000;
                c.g[T1][0] = [0u64, 0x60, 0x61, 0x62, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68]
                    [r.next_u32() as usize % 10];
            },
            map,
            &[DATA + 0x404..DATA + 0x408],
        );
    }

    // -- THREAD_yieldticks, EAThread_Yield, EAThread_WakeupAlarm -------------------------------

    /// Positive ticks (the alarm and sleep become one delay of `ticks * hblank rate / tick
    /// rate` hsyncs, 16 bits, a zero tick rate included), zero and negative ticks (the
    /// status/rotate calls, in or out of an interrupt, become a place for events).
    #[test]
    fn yieldticks_matches() {
        fakes::boundary_mapped(
            adapt_yieldticks,
            200,
            &|c, seed| {
                let mut r = base(c, seed, 0x3e52b0, 0x003e_52b0);
                c.g[A0][0] = match seed % 4 {
                    0 => 0,
                    1 => sx(r.next_u32() % 100 + 1),
                    2 => sx(0u32.wrapping_sub(1 + r.next_u32() % 4)),
                    _ => sx(r.next_u32() % 100_000 + 1),
                };
                script(
                    c,
                    EA_TIMER_GET_TICK_RATE,
                    &[[60u32, 1000, 0, 7][(seed / 4 % 4) as usize]],
                );
                c.bus.write32(0x0045_0de4, (seed / 16) % 2);
                c.bus.write32(TIMER_HBLANK_RATE, r.next_u32() % 2000);
            },
            map,
            &[],
        );
    }

    /// Milliseconds zero (events), positive (ticks from the tick rate, at least one: a rate of
    /// zero or a tiny wait) and negative; the sleep itself is a fake `THREAD_yieldticks`.
    #[test]
    fn thread_yield_matches() {
        fakes::boundary_mapped(
            adapt_thread_yield,
            200,
            &|c, seed| {
                let mut r = base(c, seed, 0x3e5398, 0x003e_5398);
                c.g[A0][0] = match seed % 4 {
                    0 => 0,
                    1 => (r.next_u32() % 100) as u64,
                    2 => sx(r.next_u32() % 4 + 0xffff_fffc),
                    _ => r.next_u32() as u64,
                };
                c.bus
                    .write32(TIMER_TICK_RATE, [60, 1000, 0, 7][(seed / 4 % 4) as usize]);
                c.bus.write32(0x0045_0de4, (seed / 16) % 2);
            },
            map,
            &[],
        );
    }

    /// The wake-up of the alarm's sleeper (`iWakeupThread` is dropped).
    #[test]
    fn wakeup_alarm_matches() {
        fakes::boundary_mapped(
            adapt_wakeup_alarm,
            16,
            &|c, seed| {
                base(c, seed, 0x3e5290, 0x003e_5290);
                c.g[A2][0] = (seed + 3) as u64;
            },
            map,
            &[],
        );
    }

    // -- EAThread_Destroy, EAThread_WaitForExit, EAThread_Exit (cluster hw4) -------------------
    //
    // The old bodies asked the kernel for thread statuses and terminated, deleted or exited
    // threads; the test machine has no such kernel any more. These are typed-only tests with
    // hand-computed expectations, on hooks that keep a list of running jobs.

    thread_local! {
        static HALTED: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
        /// The jobs running, and the ids `end_job` was asked to end.
        static RUNNING: std::cell::RefCell<Vec<i32>> = const { std::cell::RefCell::new(Vec::new()) };
        static END_CALLS: std::cell::RefCell<Vec<i32>> = const { std::cell::RefCell::new(Vec::new()) };
        /// Events delivered so far; the job ended at the event numbered `END_AT` (0: none).
        static EVENTS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
        static END_AT: std::cell::Cell<(u32, i32)> = const { std::cell::Cell::new((0, 0)) };
    }

    fn rec_fatal(_: &mut Cpu, _: u32, msg: &str) {
        HALTED.with(|h| *h.borrow_mut() = Some(msg.to_string()));
    }

    fn halted() -> Option<String> {
        HALTED.with(|h| h.borrow_mut().take())
    }

    fn halts(adapter: GuestFn, entry: u32, what: &str) {
        let mut c = crate::difftest::fresh();
        c.hooks.fatal = rec_fatal;
        c.pc = entry;
        HALTED.with(|h| *h.borrow_mut() = None);
        adapter(&mut c);
        assert!(
            halted().is_some_and(|m| m.contains(what)),
            "{what} did not halt"
        );
    }

    /// The CD read thread is never started: it halts.
    #[test]
    fn cd_read_thread_halts() {
        halts(adapt_cd_read_thread, 0x003e_3be0, "EAFile_CdReadThread");
    }

    fn job_end(_: &mut Cpu, id: i32) -> bool {
        END_CALLS.with(|e| e.borrow_mut().push(id));
        RUNNING.with(|r| {
            let mut r = r.borrow_mut();
            let at = r.iter().position(|j| *j == id);
            at.map(|i| r.remove(i)).is_some()
        })
    }

    fn job_alive(_: &mut Cpu, id: i32) -> bool {
        RUNNING.with(|r| r.borrow().contains(&id))
    }

    fn caller_101(_: &mut Cpu) -> u32 {
        0x101
    }

    fn no_job(_: &mut Cpu) -> u32 {
        0
    }

    /// Each event moves the next one on by 1000 cycles and counts; the one numbered as `END_AT`
    /// says ends its job (what an interrupt handler's `EAThread_Destroy` would do).
    fn counting_event(c: &mut Cpu) -> bool {
        let n = EVENTS.with(|e| {
            e.set(e.get() + 1);
            e.get()
        });
        let (at, id) = END_AT.with(|e| e.get());
        if n == at {
            RUNNING.with(|r| r.borrow_mut().retain(|j| *j != id));
        }
        c.next_event = c.cycles + 1000;
        false
    }

    const REC: u32 = DATA + 0x400;
    const RET: u32 = 0x0012_3450;

    /// A machine whose caller is job 0x101, with `running` the running jobs, the record at `REC`
    /// holding job `id`, the library tick count `ticks`, an event due now.
    fn jobs_machine(entry: u32, running: &[i32], id: u32, ticks: u32) -> Box<Cpu> {
        let mut c = crate::difftest::fresh();
        c.hooks.fatal = rec_fatal;
        c.hooks.thread_id = caller_101;
        c.hooks.end_job = job_end;
        c.hooks.job_alive = job_alive;
        c.hooks.event = counting_event;
        c.next_event = c.cycles;
        c.pc = entry;
        c.g[RA][0] = RET as u64;
        c.bus.write32(REC, THREAD_SIGNATURE);
        c.bus.write32(REC + 4, id);
        c.bus.write32(TIMER_IRQ_COUNT, ticks);
        RUNNING.with(|r| *r.borrow_mut() = running.to_vec());
        END_CALLS.with(|e| e.borrow_mut().clear());
        EVENTS.with(|e| e.set(0));
        END_AT.with(|e| e.set((0, 0)));
        HALTED.with(|h| *h.borrow_mut() = None);
        c
    }

    fn end_calls() -> Vec<i32> {
        END_CALLS.with(|e| e.borrow().clone())
    }

    fn running() -> Vec<i32> {
        RUNNING.with(|r| r.borrow().clone())
    }

    /// Destroy: another running job is ended (`v0` its id, back to the caller); a record whose
    /// job is not running ends nothing (`v0` 0); `-1` (the whole register) ends the caller,
    /// which unwinds from the entry instead of returning.
    #[test]
    fn destroy_ends_jobs() {
        let mut c = jobs_machine(EA_THREAD_DESTROY, &[0x101, 0x102], 0x102, 0);
        c.g[A0][0] = REC as u64;
        adapt_thread_destroy(&mut c);
        assert_eq!((c.pc, c.g[V0][0]), (RET, 0x102));
        assert_eq!((end_calls(), running()), (vec![0x102], vec![0x101]));

        let mut c = jobs_machine(EA_THREAD_DESTROY, &[0x101], 0x103, 0);
        c.g[A0][0] = REC as u64;
        adapt_thread_destroy(&mut c);
        assert_eq!((c.pc, c.g[V0][0]), (RET, 0));
        assert_eq!((end_calls(), running()), (vec![0x103], vec![0x101]));

        let mut c = jobs_machine(EA_THREAD_DESTROY, &[0x101, 0x102], 0x102, 0);
        c.g[A0][0] = u64::MAX;
        adapt_thread_destroy(&mut c);
        assert_eq!((c.pc, c.g[V0][0]), (EA_THREAD_DESTROY | UNWIND, 0x101));
        assert_eq!((end_calls(), running()), (vec![0x101], vec![0x102]));
        assert_eq!(halted(), None);
    }

    /// The typed core's view of the argument: only the whole `-1` is the caller.
    #[test]
    fn destroy_thread_argument() {
        assert_eq!(ThreadRef::from_reg(u64::MAX), ThreadRef::Caller);
        assert_eq!(
            ThreadRef::from_reg(0xffff_ffff),
            ThreadRef::Record(0xffff_ffff)
        );
        assert_eq!(ThreadRef::from_reg(REC as u64), ThreadRef::Record(REC));
    }

    /// Exit: the caller's job is ended and its code unwinds; a caller that is no running job (a
    /// handler) halts.
    #[test]
    fn exit_ends_the_caller() {
        let mut c = jobs_machine(EA_THREAD_EXIT, &[0x101, 0x102], 0, 0);
        adapt_thread_exit(&mut c);
        assert_eq!(c.pc, EA_THREAD_EXIT | UNWIND);
        assert_eq!((end_calls(), running()), (vec![0x101], vec![0x102]));
        assert_eq!(halted(), None);

        let mut c = jobs_machine(EA_THREAD_EXIT, &[0x102], 0, 0);
        c.hooks.thread_id = no_job;
        adapt_thread_exit(&mut c);
        assert!(halted().is_some_and(|m| m.contains("EAThread_Exit")));
        assert_eq!(running(), vec![0x102]);
    }

    /// Run the wait adapter with `a0 = REC`, `a1 = timeout`.
    fn wait(c: &mut Cpu, timeout: u32) {
        c.g[A0][0] = REC as u64;
        c.g[A1][0] = timeout as u64;
        adapt_wait_for_exit(c);
    }

    /// WaitForExit, every way out: a record whose job never started (0 at once), a job that is
    /// not running (1 at once), a job an event ends on the third round (1, without and with a
    /// deadline that is already past: the old loop went on only then), a deadline still ahead
    /// (0 after one round, the job still running), and a job that never ends (a halt after the
    /// bounded rounds, no return).
    #[test]
    fn wait_for_exit_paths() {
        let mut c = jobs_machine(0x003e_55e0, &[0x101], 0, 7);
        wait(&mut c, 0);
        assert_eq!((c.pc, c.g[V0][0], EVENTS.with(|e| e.get())), (RET, 0, 0));

        let mut c = jobs_machine(0x003e_55e0, &[0x101], 0x102, 7);
        wait(&mut c, 0);
        assert_eq!((c.pc, c.g[V0][0], EVENTS.with(|e| e.get())), (RET, 1, 0));

        for (ticks, timeout) in [(7, 0), (0x7fff_fffe, 4)] {
            let mut c = jobs_machine(0x003e_55e0, &[0x101, 0x102], 0x102, ticks);
            END_AT.with(|e| e.set((3, 0x102)));
            wait(&mut c, timeout);
            assert_eq!((c.pc, c.g[V0][0]), (RET, 1), "ticks {ticks:#x}");
            assert_eq!(EVENTS.with(|e| e.get()), 3);
            assert_eq!(end_calls(), Vec::<i32>::new());
        }

        let mut c = jobs_machine(0x003e_55e0, &[0x101, 0x102], 0x102, 100);
        wait(&mut c, 5);
        assert_eq!((c.pc, c.g[V0][0], EVENTS.with(|e| e.get())), (RET, 0, 1));
        assert_eq!(running(), vec![0x101, 0x102]);
        assert_eq!(halted(), None);

        let mut c = jobs_machine(0x003e_55e0, &[0x101, 0x102], 0x102, 100);
        wait(&mut c, 0);
        assert!(halted().is_some_and(|m| m.contains("EAThread_WaitForExit")));
        assert_ne!(c.pc, RET);
        assert_eq!(EVENTS.with(|e| e.get()), crate::waits::WAIT_ROUNDS);
    }

    /// The job form: the waiting job yields between polls; it sees the job end once it is gone
    /// (1), and gives up after one round before its deadline (0).
    #[test]
    fn wait_for_exit_job_yields() {
        use ssx3_ee_rt::exec::Executor;
        thread_local! {
            static DONE: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
        }
        for timeout in [0u32, 5] {
            let mut c = jobs_machine(0x003e_55e0, &[0x101, 0x102], 0x102, 100);
            DONE.with(|d| d.set(None));
            let mut jobs = Executor::new();
            jobs.spawn(&mut c, 0x101, None, move |mut cx| async move {
                let r = ea_thread_wait_for_exit_job(&mut cx, REC, timeout).await;
                DONE.with(|d| d.set(r.ok()));
            });
            if timeout == 0 {
                for _ in 0..3 {
                    jobs.poll(&mut c);
                    assert_eq!(DONE.with(|d| d.get()), None);
                }
                RUNNING.with(|r| r.borrow_mut().retain(|j| *j != 0x102));
                jobs.poll(&mut c);
                assert_eq!(DONE.with(|d| d.get()), Some(1));
            } else {
                jobs.poll(&mut c);
                assert_eq!(DONE.with(|d| d.get()), Some(0));
                assert_eq!(running(), vec![0x101, 0x102]);
            }
            assert_eq!(jobs.pending(), 0);
        }
    }

    // -- EAThread_IsCurrent, GetPriority, SetPriority, IsFinished (cluster n2) -------------------

    fn tid1(_: &mut Cpu) -> u32 {
        1
    }

    /// A thread argument: null, `-1` or a record at `DATA + 0x400` whose id word is the caller's
    /// (1, as the map answers `GetThreadId`) or another; the library's id word likewise.
    fn thread_arg(c: &mut Cpu, seed: u32, r: &mut Rng) {
        c.hooks.thread_id = tid1;
        c.bus.write32(
            DATA + 0x404,
            if seed / 3 % 2 == 0 { 1 } else { r.next_u32() },
        );
        c.bus.write32(
            CURRENT_THREAD_ID,
            if seed / 6 % 2 == 0 { 1 } else { r.next_u32() },
        );
        c.bus.write32(0x0045_0de4, seed / 12 % 2);
        c.g[A0][0] = match seed % 3 {
            0 => 0,
            1 => sx(u32::MAX),
            _ => (DATA + 0x400) as u64,
        };
    }

    /// Null (the library's id word), `-1` (answers 1) and a record; equal and unequal ids;
    /// both interrupt-flag values (the old body picked kernel calls by it, all dropped).
    #[test]
    fn thread_is_current_matches() {
        fakes::boundary_mapped(
            adapt_thread_is_current,
            48,
            &|c, seed| {
                let mut r = base(c, seed, 0x3e5440, 0x003e_5440);
                thread_arg(c, seed, &mut r);
            },
            map,
            &[],
        );
    }

    /// The old body reads the status block of the dropped `ReferThreadStatus` (the stack word
    /// `sp - 0x28`): the fixture holds 0, the priority nothing set.
    #[test]
    fn thread_get_priority_matches() {
        fakes::boundary_mapped(
            adapt_thread_get_priority,
            48,
            &|c, seed| {
                let mut r = base(c, seed, 0x3e5498, 0x003e_5498);
                thread_arg(c, seed, &mut r);
                // The machine's stack pointer is `SP`; the old frame is 0x40 bytes.
                c.bus.write32(SP - 0x40 + 0x18, 0);
            },
            map,
            &[],
        );
    }

    /// Null, `-1`, a record, both interrupt-flag values: the priority change is dropped, the
    /// answer is 1.
    #[test]
    fn thread_set_priority_matches() {
        fakes::boundary_mapped(
            adapt_thread_set_priority,
            48,
            &|c, seed| {
                let mut r = base(c, seed, 0x3e5508, 0x003e_5508);
                thread_arg(c, seed, &mut r);
                c.g[A1][0] = r.next_u32() as u64;
            },
            map,
            &[],
        );
    }

    /// A job that never started (id 0: status 0, finished) and one that exists (the old body
    /// reads status 2, waiting: not finished); both interrupt-flag values. A dead status
    /// (bit 4) is not reached: no job reports it.
    #[test]
    fn thread_is_finished_matches() {
        fakes::boundary_mapped(
            adapt_thread_is_finished,
            32,
            &|c, seed| {
                let mut r = base(c, seed, 0x3e5580, 0x003e_5580);
                let id = if seed % 2 == 0 { 0 } else { r.next_u32() | 1 };
                c.bus.write32(DATA + 0x404, id);
                c.bus.write32(0x0045_0de4, seed / 2 % 2);
                c.g[A0][0] = (DATA + 0x400) as u64;
                c.bus.write32(SP - 0x40, if id == 0 { 0 } else { 2 });
            },
            map,
            &[],
        );
    }

    /// Typed only: a priority comes back for the thread it was set on, per id.
    #[test]
    fn thread_priority_roundtrip() {
        let mut c = crate::difftest::fresh();
        c.hooks.thread_id = tid1;
        c.bus.write32(DATA + 0x404, 5);
        assert_eq!(ea_thread_get_priority(&mut c, DATA + 0x400), 0);
        assert_eq!(ea_thread_set_priority(&mut c, DATA + 0x400, 0x63), 1);
        assert_eq!(ea_thread_set_priority(&mut c, THREAD_SELF, 0x61), 1);
        assert_eq!(ea_thread_get_priority(&mut c, DATA + 0x400), 0x63);
        assert_eq!(ea_thread_get_priority(&mut c, THREAD_SELF), 0x61);
    }

    // -- EATimer_Init -------------------------------------------------------------------------

    /// The fixtures' rates and the tick period each asks the machine for, in EE cycles, worked
    /// out by hand: compare = (hz / 2 + counts per second) / hz in 16 bits, a count being
    /// `2 * prescale` EE cycles (the bus clock over 1, 16 or 256). 0 is 100 Hz: 5760 counts of
    /// 512 cycles; 60 Hz: 9600 of 512, 1/60 s; 1 Hz: 576000 counts are 51712 in 16 bits; 3150 Hz:
    /// 46811 of 2; `i32::MIN` and `0x7fffffff`: compare 0, met when the count wraps (0x10000
    /// counts of 512 and of 2).
    const TIMER_RATES: [(i32, u64); 15] = [
        (0, 2_949_120),
        (1, 26_476_544),
        (50, 5_898_240),
        (60, 4_915_200),
        (100, 2_949_120),
        (195, 1_512_448),
        (196, 1_504_640),
        (197, 1_497_024),
        (3000, 98_304),
        (3149, 93_664),
        (3150, 93_622),
        (5000, 58_982),
        (1_000_000, 294),
        (i32::MIN, 33_554_432),
        (0x7fff_ffff, 131_072),
    ];

    thread_local! {
        /// The seed being set up, and the `tick_timer` calls made, by seed.
        static TICK_SEED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
        static TICK_CALLS: std::cell::RefCell<Vec<(u32, Option<TickTimer>)>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }

    /// The test's `tick_timer` hook: logs the request under the seed being run.
    fn rec_tick_timer(_: &mut Cpu, t: Option<TickTimer>) {
        let seed = TICK_SEED.with(|s| s.get());
        TICK_CALLS.with(|l| l.borrow_mut().push((seed, t)));
    }

    /// The tick request `EATimer_Init` makes for `hz`.
    fn tick_request(hz: i32) -> Option<TickTimer> {
        let (_, cycles) = TIMER_RATES.iter().find(|r| r.0 == hz)?;
        Some(TickTimer {
            period: Time::from_cycles(*cycles),
            entry: 0x003e_4db8,
        })
    }

    /// Every prescaler and its edges, the game's 60 Hz, and the divisions by zero (`i32::MIN`,
    /// `i32::MAX` give a zero compare value); the second call (the handler mark set); the video
    /// mode known, or not with a zero compare (the old calibration's wait is empty then: no mode
    /// is set on either side). The calibration with a wait is the typed-only
    /// [`timer_init_takes_the_video_mode_from_the_machine`]: the old body waits for timer
    /// interrupts a test machine never raises.
    ///
    /// Not compared any more: the old body's timer 1 programming (`T1_COUNT`, `T1_COMP`,
    /// `T1_MODE`, registers outside RAM), its `AddIntcHandler` and `EnableIntc(10)` (gated fakes
    /// that record nothing; the typed side asks for the tick with `Hooks::tick_timer` instead),
    /// and the handler id it stored (the `AddIntcHandler` fake answers 1, the mark the typed side
    /// stores). The tick requests the typed side makes are checked against
    /// [`TIMER_RATES`] after the run, one per seed that installs.
    #[test]
    fn timer_init_matches() {
        const SEEDS: u32 = 210;
        let installed = |seed: u32| seed % 7 == 3;
        let hz = |seed: u32| TIMER_RATES[(seed % 15) as usize].0;
        TICK_CALLS.with(|l| l.borrow_mut().clear());
        fakes::boundary_mapped(
            adapt_timer_init,
            SEEDS,
            &|c, seed| {
                let mut r = base(c, seed, 0x3e4af0, 0x003e_4af0);
                TICK_SEED.with(|s| s.set(seed));
                c.hooks.tick_timer = rec_tick_timer;
                let hz = hz(seed);
                let zero_compare = hz == i32::MIN || hz == 0x7fff_ffff;
                c.bus
                    .write32(TIMER_HANDLER_ID, if installed(seed) { 0x1234 } else { 0 });
                c.bus.write32(TIMER_TICK_RATE, r.next_u32());
                c.bus.write32(
                    TIMER_HBLANK_RATE,
                    if zero_compare && seed % 2 == 0 {
                        0
                    } else {
                        0x3d09
                    },
                );
                c.bus.write32(TIMER_IRQ_COUNT, r.next_u32() >> 1);
                c.g[A0][0] = sx(hz as u32);
            },
            map,
            &[],
        );
        let want: Vec<_> = (0..crate::difftest::seed_count(SEEDS))
            .filter(|&s| !installed(s))
            .map(|s| (s, tick_request(hz(s))))
            .collect();
        assert_eq!(TICK_CALLS.with(|l| l.take()), want);
    }

    /// The video mode without the calibration's wait: from the H-blanks an NTSC machine has in
    /// the ticks-per-interrupt periods the old body waited on timer 0 for. The game's 60 Hz and
    /// the rates whose periods make a second give NTSC (1); 195 and 197 Hz fall 0.5 % short of a
    /// second and read as PAL (2), as the measurement on the console did; 1 Hz (1.2 % short) and
    /// a zero compare (no wait) set none; a known mode is not set again. Then the shutdown
    /// handler, the "installed" mark and the tick request.
    #[test]
    fn timer_init_takes_the_video_mode_from_the_machine() {
        for (hz, hblank_rate, mode) in [
            (0, 0, Some(1)),
            (60, 0, Some(1)),
            (195, 0, Some(2)),
            (196, 0, Some(1)),
            (197, 0, Some(2)),
            (3000, 0, Some(1)),
            (3150, 0, Some(1)),
            (1_000_000, 0, Some(1)),
            (1, 0, None),
            (i32::MIN, 0, None),
            (60, 0x3d09, None),
        ] {
            let mut c = crate::difftest::fresh();
            let _ = base(&mut c, 0, 0x3e4af0, 0x003e_4af0);
            c.hooks.tick_timer = rec_tick_timer;
            TICK_SEED.with(|s| s.set(0));
            TICK_CALLS.with(|l| l.borrow_mut().clear());
            ww(&mut c, TIMER_HANDLER_ID, 0);
            ww(&mut c, TIMER_HBLANK_RATE, hblank_rate);
            ww(&mut c, TIMER_IRQ_COUNT, 0x1234);
            let ticks = eatimer_init(&mut c, hz).unwrap();
            assert_eq!(ticks, rw(&mut c, TIMER_TICK_RATE), "hz {hz}");
            let mut want = vec![];
            if let Some(m) = mode {
                want.push((EA_TIMER_SET_VIDEO_MODE, m));
            }
            want.push((EA_ADD_SHUTDOWN_HANDLER, EA_TIMER_SHUTDOWN));
            let calls = fakes::logged_targets(&mut c);
            let got: Vec<_> = (0..calls.len() as u32)
                .map(|i| {
                    let at = fakes::LOG_START + 0x220 * i + 0x10 + 16 * A0 as u32;
                    (calls[i as usize], c.bus.read64(at) as u32)
                })
                .collect();
            assert_eq!(got, want, "hz {hz}");
            assert_eq!(rw(&mut c, TIMER_HANDLER_ID), TIMER_INSTALLED, "hz {hz}");
            assert_eq!(
                TICK_CALLS.with(|l| l.take()),
                [(0, tick_request(hz))],
                "hz {hz}"
            );
        }
    }

    /// The H-blank count and the video mode at the edges of the three ranges.
    #[test]
    fn video_mode_ranges() {
        for (d, mode) in [
            (15700, None),
            (15701, Some(1)),
            (15799, Some(1)),
            (15800, None),
            (15575, None),
            (15576, Some(2)),
            (15674, Some(2)),
            (15675, None),
            (28800, None),
            (28801, Some(3)),
            (31999, Some(3)),
            (32000, None),
            (0, None),
        ] {
            assert_eq!(video_mode(d), mode, "{d}");
        }
        // A second of 60 Hz ticks: 15734 H-blanks (the count is 16 bits).
        let period = tick_period(256, 9600);
        assert_eq!(measured_hblanks(60, period), 15734);
        assert_eq!(measured_hblanks(0, period), 0);
        // Five seconds: 78672 H-blanks, as the 16-bit difference of two counts.
        assert_eq!(measured_hblanks(5 * 60, period), 78_672 & 0xffff);
        assert_eq!(tick_period(1, 0), Time::from_bus_cycles(0x1_0000));
    }

    // =========================================================================================
    // The request layer (`target/gate/native/n3/list-n3-w1-eafile.txt`).
    //
    // The callees of these functions (the mutex, the request and handle pools, the platform
    // layer, libc, the thread and timer services, ...) are faked like the CD callees above, with
    // their own gate word ([`GATE_FS`]) so the other tests of this unit never see them. A fixture
    // scripts a callee's results with [`fs_script`], and can make a callee's `n`-th call write a
    // word ([`side`]: a request that completes while it is waited for). The callees that take
    // five or six arguments log `t0` (and `t1`) into [`FS_LOG`], which the RAM comparison reads
    // (the boundary oracle itself compares `a0`-`a3` only). A result-returning function is
    // compared through [`RESULT`] (both sides store their `v0` there).
    // =========================================================================================

    const GATE_FS: u32 = GATE + 8;
    const FS_MAGIC: u32 = 0x6561_f5f5;
    /// Where both sides store the function's `v0`.
    const RESULT: u32 = GATE + 0x10;
    /// A side effect: [callee, the call that triggers it (1-based), address, value, calls so far].
    const FS_SIDE: u32 = GATE + 0x40;
    const FS_SCRIPTS: u32 = GATE + 0x1000;
    const FS_LOG: u32 = GATE + 0x2000;
    /// The callees a fixture scripts or logs (a script is `[count, next, values...]`).
    const FS_CALLEES: &[u32] = &[
        EA_FILE_ALLOC_FILE_HANDLE,
        BIG_FILE_FIND_ENTRY,
        STRCHR,
        STRCMP,
        EA_FILE_PLATFORM_OPEN,
        BIG_FILE_GET_TYPE,
        BIG_FILE_GET_HEADER_SIZE,
        EA_THREAD_IS_CURRENT,
        EA_THREAD_YIELD,
        EA_TIMER_SERVICE_CALLBACKS,
        EA_FILE_QUEUE_READ,
        // The wrappers' callees (list n3-w2).
        EA_FILE_RELEASE_REQUEST,
        EA_FILE_QUEUE_OPEN,
        EA_FILE_QUEUE_CLOSE,
        EA_FILE_QUEUE_EXISTS,
        EA_FILE_QUEUE_GET_SIZE,
        EA_FILE_QUEUE_MOUNT_BIG,
        EA_FILE_QUEUE_UNMOUNT_BIG,
        EA_FILE_GET_REQUEST_STATUS,
        EA_FILE_OPEN,
        // The load helpers' callees (list n3-w3).
        EA_FILE_CALL_WITH_PRIORITY,
        EA_FILE_LOAD_FILE,
        EA_FILE_LOAD_FILE_GET_SIZE,
        EA_FILE_LOAD_FILE_INTO,
        EAC_GET_UNPACKED_SIZE,
        REFPACK_UNPACK,
        // The CD table and host file callees (list n3-w4).
        SCE_OPEN,
        SCE_CLOSE,
        SCE_READ,
        SCE_WRITE,
        BSEARCH,
        EA_FILE_CD_LOOKUP,
        EA_FILE_PARSE_BIG_PATH,
    ];

    /// Fixture memory (clear of the fakes' pointers below 0x84_0000 and of the gate).
    const FX: u32 = DATA + 0x5_0000;
    const FX_OPS: u32 = FX;
    const FX_HANDLES: u32 = FX + 0x1000;
    const FX_BIGS: u32 = FX + 0x2000;
    const FX_REQS: u32 = FX + 0x3000;
    const FX_MISC: u32 = FX + 0x4000;
    const FX_HEADERS: u32 = FX + 0x5000;

    /// Run `old` and `typed` and store each one's `v0` in [`RESULT`] afterwards.
    macro_rules! with_v0 {
        ($old:path, $typed:path) => {{
            fn old(c: &mut Cpu) {
                $old(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn typed(c: &mut Cpu) {
                $typed(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            (old as fn(&mut Cpu), typed as fn(&mut Cpu))
        }};
    }

    fn fs_slot(addr: u32) -> u32 {
        FS_CALLEES
            .iter()
            .position(|&a| a == addr)
            .expect("a scripted callee is in FS_CALLEES") as u32
    }

    /// Give callee `addr` the results `vals` (cycled).
    fn fs_script(c: &mut Cpu, addr: u32, vals: &[u32]) {
        let base = FS_SCRIPTS + fs_slot(addr) * 0x40;
        c.bus.write32(base, vals.len() as u32);
        c.bus.write32(base + 4, 0);
        for (i, v) in vals.iter().enumerate() {
            c.bus.write32(base + 8 + 4 * i as u32, *v);
        }
    }

    /// The `nth` call (1-based) of `callee` writes `value` at `at`.
    fn side(c: &mut Cpu, callee: u32, nth: u32, at: u32, value: u32) {
        c.bus.write32(FS_SIDE, callee);
        c.bus.write32(FS_SIDE + 4, nth);
        c.bus.write32(FS_SIDE + 8, at);
        c.bus.write32(FS_SIDE + 12, value);
        c.bus.write32(FS_SIDE + 16, 0);
    }

    fn fake_call_fs(c: &mut Cpu, addr: u32) {
        let ra = c.g[RA][0] as u32;
        if addr == EA_FILE_QUEUE_READ
            || addr == BIG_FILE_FIND_ENTRY
            || addr == EA_FILE_TRANSFER_CHUNKED
        {
            let n = c.bus.read32(FS_LOG);
            c.bus.write32(FS_LOG, n + 1);
            let t0 = c.g[T0][0] as u32;
            let t1 = if addr == EA_FILE_QUEUE_READ || addr == EA_FILE_TRANSFER_CHUNKED {
                c.g[T1][0] as u32
            } else {
                0
            };
            c.bus.write32(FS_LOG + 4 + 8 * n, t0);
            c.bus.write32(FS_LOG + 8 + 8 * n, t1);
        }
        if addr == EA_FILE_CALL_WITH_PRIORITY
            && [EA_FILE_LOAD_FILE_WORKER, EA_FILE_LOAD_FILE_GET_SIZE_WORKER]
                .contains(&(c.g[A0][0] as u32))
        {
            // The request is on the stack, which nobody compares.
            let request = c.g[A3][0] as u32;
            let n = c.bus.read32(FS_LOG);
            c.bus.write32(FS_LOG, n + 2);
            for (i, field) in (0..).zip([LREQ_PATH, LREQ_ARG, LREQ_FLAG]) {
                let v = c.bus.read32(request + field);
                c.bus.write32(FS_LOG + 4 + 8 * n + 4 * i, v);
            }
        }
        fakes::fake(c, addr, ra);
        if let Some(slot) = FS_CALLEES.iter().position(|&a| a == addr) {
            let base = FS_SCRIPTS + slot as u32 * 0x40;
            let n = c.bus.read32(base);
            if n != 0 {
                let i = c.bus.read32(base + 4);
                c.bus.write32(base + 4, i.wrapping_add(1));
                let v = c.bus.read32(base + 8 + 4 * (i % n));
                c.g[V0][0] = sx(v);
            }
        }
        for at_side in [FS_SIDE, FS_SIDE2] {
            if c.bus.read32(at_side) == addr {
                let n = c.bus.read32(at_side + 16) + 1;
                c.bus.write32(at_side + 16, n);
                if n == c.bus.read32(at_side + 4) {
                    let (at, v) = (c.bus.read32(at_side + 8), c.bus.read32(at_side + 12));
                    c.bus.write32(at, v);
                }
            }
        }
    }

    fn gated_fs<const A: u32>(c: &mut Cpu) {
        if c.bus.read32(GATE_FS) != FS_MAGIC {
            return fakes::fall_back(c);
        }
        fake_call_fs(c, A)
    }

    macro_rules! hook_fs {
        ($(($addr:literal, $slot:path)),* $(,)?) => {
            fn hook_fs() {
                $( fakes::hook(ssx3_game_base::ports::named(stringify!($slot)), gated_fs::<$addr>); )*
            }
        };
    }

    hook_fs! {
        (0x003e_5700, ssx3_ee::s14::OVERRIDE_003E5700),
        (0x003e_5760, ssx3_ee::s14::OVERRIDE_003E5760),
        (0x003d_e670, ssx3_ee::s14::OVERRIDE_003DE670),
        (0x003d_e7b0, ssx3_ee::s14::OVERRIDE_003DE7B0),
        (0x003d_e668, ssx3_ee::s14::OVERRIDE_003DE668),
        (0x003d_dfa8, ssx3_ee::s14::OVERRIDE_003DDFA8),
        (0x003d_e800, ssx3_ee::s14::OVERRIDE_003DE800),
        (0x003d_e8c0, ssx3_ee::s14::OVERRIDE_003DE8C0),
        (0x003d_d310, ssx3_ee::s14::OVERRIDE_003DD310),
        (0x003d_d648, ssx3_ee::s14::OVERRIDE_003DD648),
        (0x003d_cf70, ssx3_ee::s14::OVERRIDE_003DCF70),
        (0x003d_cd98, ssx3_ee::s14::OVERRIDE_003DCD98),
        (0x003d_cc88, ssx3_ee::s14::OVERRIDE_003DCC88),
        (0x003e_4040, ssx3_ee::s14::OVERRIDE_003E4040),
        (0x003e_3020, ssx3_ee::s14::OVERRIDE_003E3020),
        (0x003e_3208, ssx3_ee::s14::OVERRIDE_003E3208),
        (0x003e_32f8, ssx3_ee::s14::OVERRIDE_003E32F8),
        (0x003e_34e8, ssx3_ee::s14::OVERRIDE_003E34E8),
        (0x003e_3538, ssx3_ee::s14::OVERRIDE_003E3538),
        (0x003e_3350, ssx3_ee::s14::OVERRIDE_003E3350),
        (0x003e_3478, ssx3_ee::s14::OVERRIDE_003E3478),
        (0x003e_2768, ssx3_ee::s14::OVERRIDE_003E2768),
        (0x003e_2500, ssx3_ee::s14::OVERRIDE_003E2500),
        (0x003e_2580, ssx3_ee::s14::OVERRIDE_003E2580),
        (0x003e_5440, ssx3_ee::s14::OVERRIDE_003E5440),
        (0x003e_5398, ssx3_ee::s14::OVERRIDE_003E5398),
        (0x003e_5928, ssx3_ee::s14::OVERRIDE_003E5928),
        (0x0041_6404, ssx3_ee::s15::OVERRIDE_00416404),
        (0x0041_6ce0, ssx3_ee::s15::OVERRIDE_00416CE0),
        (0x0041_65a8, ssx3_ee::s15::OVERRIDE_004165A8),
    }

    /// [`base`] with the request layer's fakes open and no scripts, side effect or log.
    fn base_fs(c: &mut Cpu, seed: u32, salt: u64, entry: u32) -> Rng {
        let r = base(c, seed, salt, entry);
        hook_fs();
        c.bus.write32(GATE_FS, FS_MAGIC);
        c.bus.write32(FS_SIDE, 0);
        c.bus.write32(FS_LOG, 0);
        for slot in 0..FS_CALLEES.len() as u32 {
            c.bus.write32(FS_SCRIPTS + slot * 0x40, 0);
        }
        // The jump tables of the old bodies (`.rodata`, not in a test machine's RAM): the
        // completion results (0x495d40) and the commands (0x495d80), types 2 to 10.
        const RELEASE_TABLE: [u32; 9] = [
            0x3dd3a4, 0x3dd3ac, 0x3dd3c0, 0x3dd3c8, 0x3dd3b8, 0x3dd3ac, 0x3dd3b8, 0x3dd3a4,
            0x3dd3ac,
        ];
        const COMMAND_TABLE: [u32; 9] = [
            0x3de108, 0x3de308, 0x3de350, 0x3de3b4, 0x3de3d4, 0x3de3f0, 0x3de108, 0x3de3f0,
            0x3de3f0,
        ];
        for i in 0..9u32 {
            c.bus
                .write32(0x0049_5d40 + 4 * i, RELEASE_TABLE[i as usize]);
            c.bus
                .write32(0x0049_5d80 + 4 * i, COMMAND_TABLE[i as usize]);
        }
        r
    }

    /// The request handle word of slot `index` (type `ty`, serial `serial`).
    fn op_word(index: u32, ty: u32, serial: u32) -> u32 {
        (index << 24) | (ty << 20) | (serial & 0xf_ffff)
    }

    /// The manager `FS` with `ops` request slots (word 0: its index and `serial`) and `handles`
    /// handle records, at [`FX_OPS`] and [`FX_HANDLES`].
    fn fs_pool(c: &mut Cpu, ops: u32, handles: u32) {
        c.bus.write32(FS_MAXOPS, ops);
        c.bus.write32(FS_MAXOPEN, handles);
        c.bus.write32(FS_MINPRIO, 0xff);
        c.bus.write32(FS_OPLIST, FX_OPS);
        c.bus.write32(FS_HANDLES, FX_HANDLES);
        c.bus.write32(REQ_SERIAL, 7);
        for i in 0..ops {
            c.bus
                .write32(FX_OPS + OP_SIZE * i, op_word(i, 0, 0x100 + i));
        }
    }

    /// One request slot: type, status, error, priority, user data, value, amount, data, handle.
    fn op_fill(c: &mut Cpu, slot: u32, r: &mut Rng) {
        c.bus.write32(slot + OP_STATUS, 0);
        c.bus.write32(slot + OP_ERROR, r.next_u32() % 4);
        c.bus.write32(slot + OP_PRIORITY, 1 + r.next_u32() % 6);
        c.bus.write32(slot + OP_USERDATA, r.next_u32());
        c.bus.write32(slot + OP_VALUE, r.next_u32() % 0x1000);
        c.bus.write32(slot + OP_AMOUNT, r.next_u32() % 0x1000);
        c.bus.write32(slot + OP_DATA, FX_MISC + 0x400);
        c.bus.write32(slot + OP_HANDLE, FX_HANDLES);
    }

    // -- EAFile_ReleaseRequest ----------------------------------------------------------------

    /// Branches: status 0, a status above 1, below -2 (nothing but the free); status 1 for
    /// every type 0 to 11 and 15 (open/addbig the handle, close/null/delbig the status,
    /// size/exists the value, read the amount, write the amount with the file's length below or
    /// above the end, the others 0); status -1 and -2 with the open and addbig types (the handle
    /// freed first) and with others.
    #[test]
    fn release_request_matches() {
        const CASES: [(i32, u32); 22] = [
            (0, 2),
            (2, 2),
            (-3, 2),
            (-1, 2),
            (-2, 9),
            (-1, 4),
            (-2, 3),
            (1, 0),
            (1, 1),
            (1, 2),
            (1, 3),
            (1, 4),
            (1, 5),
            (1, 6),
            (1, 7),
            (1, 8),
            (1, 9),
            (1, 10),
            (1, 11),
            (1, 15),
            (1, 5),
            (1, 5),
        ];
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_release_request
        );
        fakes::boundary_mapped(
            typed,
            66,
            &|c, seed| {
                let mut r = base_fs(c, seed, 0x3dd310, 0x003d_d310);
                let (status, ty) = CASES[(seed % 22) as usize];
                let index = 1 + seed / 22 % 3;
                fs_pool(c, 4, 3);
                let serial = 0x100 + r.next_u32() % 0xf000;
                let slot = FX_OPS + index * OP_SIZE;
                let word = op_word(index, ty, serial);
                c.bus.write32(slot, word);
                op_fill(c, slot, &mut r);
                c.bus.write32(slot + OP_STATUS, status as u32);
                c.bus.write32(slot + OP_AMOUNT, r.next_u32() % 0x400);
                c.bus.write32(slot + OP_VALUE, r.next_u32() % 0x400);
                let handle = FX_HANDLES + H_SIZE * (index % 3);
                c.bus.write32(slot + OP_HANDLE, handle);
                c.bus.write32(handle + H_LENGTH, r.next_u32() % 0x400);
                c.g[A0][0] = sx(word);
            },
            map,
            &[],
        );
    }

    // -- EAFile_StrICmp -----------------------------------------------------------------------

    /// Branches: equal strings of different case, a difference at the first and a later
    /// character, one string ending first (either), the empty strings, characters between the
    /// letter ranges (not lowered), a high byte (a negative table index) lowered or not.
    #[test]
    fn str_icmp_matches() {
        const PAIRS: [(&[u8], &[u8]); 13] = [
            (b"abc\0", b"ABC\0"),
            (b"abc\0", b"abd\0"),
            (b"Hello\0", b"hello!\0"),
            (b"\0", b"\0"),
            (b"a\0", b"\0"),
            (b"\0", b"a\0"),
            (b"Zz\0", b"zZ\0"),
            (b"@[`{\0", b"@[`{\0"),
            (b"\xc0a\0", b"\xc0A\0"),
            (b"\xe0\0", b"\xc0\0"),
            (b"File.Big\0", b"file.big\0"),
            (b"X\0", b"x\0"),
            (b"Zebra\0", b"apple\0"),
        ];
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_str_icmp
        );
        fakes::boundary_mapped(
            typed,
            26,
            &|c, seed| {
                let mut r = base_fs(c, seed, 0x3e2490, 0x003e_2490);
                for ch in 0..0x100u32 {
                    let signed = ch as u8 as i8 as i32 as u32;
                    let upper = (0x41..=0x5a).contains(&ch) || ch == 0xc0;
                    let bits = (r.next_u32() & 0xfe) as u8 | upper as u8;
                    c.bus.write8(CTYPE_TABLE.wrapping_add(signed), bits);
                }
                let (a, b) = PAIRS[(seed % 13) as usize];
                let (a, b) = if seed / 13 % 2 == 0 { (a, b) } else { (b, a) };
                put(c, FX_MISC, a);
                put(c, FX_MISC + 0x100, b);
                c.g[A0][0] = FX_MISC as u64;
                c.g[A1][0] = (FX_MISC + 0x100) as u64;
            },
            map,
            &[],
        );
    }

    // -- EAFile_QueueRead ---------------------------------------------------------------------

    /// Branches: a null file (error 6, signal) or a file; the read inside the file, ending past
    /// it (cut to the length), starting past it (a negative count), a zero length. `t0` and `t1`
    /// (priority and user data) are not in the call log: nothing for them here, the request
    /// fields they land in are compared through RAM.
    #[test]
    fn queue_read_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_queue_read
        );
        fakes::boundary_mapped(
            typed,
            120,
            &|c, seed| {
                let mut r = base_fs(c, seed, 0x3dd648, 0x003d_d648);
                let file = if seed % 6 == 0 { 0 } else { FX_HANDLES };
                let length = [0x100u32, 0x1000, 0x20000, 0][(seed / 6 % 4) as usize];
                c.bus.write32(FX_HANDLES + H_LENGTH, length);
                let offset = [0u32, 0x80, 0xff0, 0x1000, 0x30000][(seed / 24 % 5) as usize];
                let size = [1u32, 0x80, 0x1000, 0x40000][(seed % 4) as usize];
                c.g[A0][0] = file as u64;
                c.g[A1][0] = offset as u64;
                c.g[A2][0] = FX_MISC as u64;
                c.g[A3][0] = size as u64;
                c.g[T0][0] = sx(r.next_u32());
                c.g[T1][0] = sx(r.next_u32());
            },
            map,
            &[],
        );
    }

    // -- EAFile_AllocRequest ------------------------------------------------------------------

    /// Branches: the first, a later or the last slot free (the busy slots in states 1 to 15), the
    /// serial plain, one below the wrap and at the wrap (reset to 1), a negative slot count (no
    /// scan). Not reachable: every slot taken or a zero count (the old body spun forever; the
    /// typed one halts).
    #[test]
    fn alloc_request_matches() {
        const SERIALS: [u32; 4] = [7, 0xf_fffe, 0xf_ffff, 0x10_0001];
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_alloc_request
        );
        fakes::boundary_mapped(
            typed,
            72,
            &|c, seed| {
                let mut r = base_fs(c, seed, 0x3de670, 0x003d_e670);
                let ops = 2 + seed % 3;
                fs_pool(c, ops, 3);
                let free = seed / 3 % ops;
                for i in 0..ops {
                    let state = if i < free { 1 + r.next_u32() % 15 } else { 0 };
                    let word = (r.next_u32() & 0xff0f_ffff) | (state << 20);
                    c.bus.write32(FX_OPS + OP_SIZE * i, word);
                }
                c.bus.write32(REQ_SERIAL, SERIALS[(seed / 9 % 4) as usize]);
                if seed % 11 == 10 {
                    c.bus.write32(FS_MAXOPS, 0xffff_ffff);
                }
            },
            map,
            &[],
        );
    }

    // -- EAFile_QueueOpen ---------------------------------------------------------------------

    /// Branches: a file handle available or not (error 2, signal), the name copied either way.
    #[test]
    fn queue_open_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_queue_open
        );
        fakes::boundary_mapped(
            typed,
            16,
            &|c, seed| {
                let mut r = base_fs(c, seed, 0x3dd4e8, 0x003d_d4e8);
                if seed % 4 == 0 {
                    fs_script(c, EA_FILE_ALLOC_FILE_HANDLE, &[0]);
                }
                c.g[A0][0] = FX_MISC as u64;
                c.g[A1][0] = r.next_u32() as u64;
                c.g[A2][0] = sx(r.next_u32());
                c.g[A3][0] = sx(r.next_u32());
            },
            map,
            &[],
        );
    }

    // -- EAFile_QueueClose --------------------------------------------------------------------

    /// Branches: an empty archive list, the handle at the first, a later or no node (the
    /// failure with error 3 and the signal).
    #[test]
    fn queue_close_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_queue_close
        );
        fakes::boundary_mapped(
            typed,
            48,
            &|c, seed| {
                let mut r = base_fs(c, seed, 0x3dd5a0, 0x003d_d5a0);
                let nodes = seed % 4;
                let target = [0usize, 1, 2, 9][(seed / 4 % 4) as usize];
                let handle = FX_HANDLES + H_SIZE * 2;
                let mut head = 0;
                for i in (0..nodes).rev() {
                    let node = FX_BIGS + 0x18 * i;
                    c.bus.write32(
                        node + BIG_HANDLE,
                        if i as usize == target {
                            handle
                        } else {
                            FX_HANDLES + H_SIZE * (i % 2)
                        },
                    );
                    c.bus.write32(node + BIG_NEXT, head);
                    head = node;
                }
                c.bus.write32(FS_BIGLIST, head);
                c.g[A0][0] = handle as u64;
                c.g[A1][0] = sx(r.next_u32());
                c.g[A2][0] = sx(r.next_u32());
            },
            map,
            &[],
        );
    }

    // -- EAFile_AllocFileHandle / EAFile_FreeFileHandle ---------------------------------------

    /// Branches: the first, second or third handle free (the used ones nonzero). Not reachable:
    /// every handle used (the old body spun forever; the typed one halts).
    #[test]
    fn alloc_file_handle_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_alloc_file_handle
        );
        fakes::boundary_mapped(
            typed,
            12,
            &|c, seed| {
                let mut r = base_fs(c, seed, 0x3de800, 0x003d_e800);
                fs_pool(c, 4, 3);
                let free = seed % 3;
                for i in 0..3 {
                    let word = if i < free { 1 + r.next_u32() % 1000 } else { 0 };
                    c.bus.write32(FX_HANDLES + H_SIZE * i, word);
                }
            },
            map,
            &[],
        );
    }

    #[test]
    fn free_file_handle_matches() {
        fakes::boundary_mapped(
            adapt_free_file_handle,
            4,
            &|c, seed| {
                base_fs(c, seed, 0x3de8c0, 0x003d_e8c0);
                c.g[A0][0] = (FX_HANDLES + H_SIZE * (seed % 3)) as u64;
            },
            map,
            &[],
        );
    }

    // -- EAFile_ServiceQueue ------------------------------------------------------------------

    /// Fixture by seed: the type of the queued requests (`seed % 12`: 0 to 11, so every command
    /// and the out-of-range ones), a variant (`seed / 12 % 6`: for open/exists the name form
    /// plain, `|entry` and `archive|entry` and whether the flags ask for the platform file; for
    /// the other commands whether the handle is inside an archive, the amount's sign, the error
    /// word), and random choices: no new request, one into an empty queue or one into a queue of
    /// two (every insertion place by priority); idle, busy, paused, or a lowest allowed priority
    /// that refuses the head; cancelled requests; the platform open refused or accepted; archives
    /// found or not (by name too).
    #[test]
    fn service_queue_matches() {
        fakes::boundary_mapped(
            adapt_service_queue,
            864,
            &|c, seed| {
                let mut r = base_fs(c, seed, 0x3ddfa8, 0x003d_dfa8);
                fs_pool(c, 4, 3);
                let ty = seed % 12;
                let variant = seed / 12 % 6;
                let mode = r.next_u32() % 3;
                let state = [0u32, 0, 0, 0, 1, 2, 3][(r.next_u32() % 7) as usize];
                let cancelled = r.next_u32() % 5 == 0;
                let handle = FX_HANDLES;
                // The requests: the new one and two queued ones, sorted by priority.
                let reqs = [FX_REQS, FX_REQS + 0x30, FX_REQS + 0x60];
                for (i, req) in reqs.iter().enumerate() {
                    op_fill(c, *req, &mut r);
                    c.bus.write32(*req, op_word(i as u32, ty, 0x200 + i as u32));
                    c.bus.write32(*req + OP_CANCELLED, cancelled as u32);
                    c.bus.write32(*req + OP_HANDLE, handle);
                    c.bus
                        .write32(*req + OP_ERROR, [0, 5, 0][(variant % 3) as usize]);
                    c.bus.write32(
                        *req + OP_AMOUNT,
                        [0u32, 0x40, 0xffff_fff0][(variant / 2 % 3) as usize],
                    );
                    c.bus.write32(
                        *req + OP_VALUE,
                        (variant >= 3) as u32 | (r.next_u32() & 0x70),
                    );
                }
                let (p1, p2) = (1 + r.next_u32() % 4, 1 + r.next_u32() % 4);
                let (p1, p2) = (p1.min(p2), p1.max(p2));
                c.bus.write32(reqs[1] + OP_PRIORITY, p1);
                c.bus.write32(reqs[2] + OP_PRIORITY, p2);
                c.bus.write32(reqs[1] + OP_NEXT, reqs[2]);
                c.bus.write32(reqs[2] + OP_NEXT, 0);
                match mode {
                    1 => {
                        c.bus.write32(FS_QHEAD, 0);
                        c.bus.write32(FS_QUEUED, 0);
                    }
                    _ => {
                        c.bus.write32(FS_QHEAD, reqs[1]);
                        c.bus.write32(FS_QUEUED, 2);
                    }
                }
                match state {
                    1 => c.bus.write32(FS_EXEC, FX_REQS + 0x100),
                    2 => c.bus.write32(FS_PAUSED, 1),
                    3 => c.bus.write32(FS_MINPRIO, 2),
                    _ => {}
                }
                // The handle: its name and where it lives.
                let name: &[u8] = match variant % 3 {
                    0 => b"data.dat\0",
                    1 => b"|entry.x\0",
                    _ => b"big.big|entry.x\0",
                };
                put(c, handle + H_NAME, name);
                c.bus.write32(handle + H_INFO, 0x77);
                c.bus.write32(handle + H_LENGTH, 0x500);
                c.bus.write32(
                    handle + H_BIGOFFSET,
                    if variant % 2 == 0 { 0 } else { 0x1000 },
                );
                // The open archives: two nodes with archive handles and header buffers.
                let archives = FX_HANDLES + H_SIZE;
                for i in 0..2u32 {
                    let node = FX_BIGS + 0x18 * i;
                    c.bus.write32(node + BIG_HEADER, FX_HEADERS + 0x100 * i);
                    c.bus.write32(node + BIG_HANDLE, archives + H_SIZE * i);
                    c.bus
                        .write32(node + BIG_NEXT, if i == 0 { FX_BIGS + 0x18 } else { 0 });
                    put(c, archives + H_SIZE * i + H_NAME, b"big.big\0");
                    c.bus.write32(archives + H_SIZE * i + H_INFO, 0x90 + i);
                }
                c.bus
                    .write32(FS_BIGLIST, if r.next_u32() % 6 == 0 { 0 } else { FX_BIGS });
                // The callees' answers.
                let bar = handle + H_NAME + 3;
                fs_script(c, STRCHR, &[if variant % 3 == 0 { 0 } else { bar }]);
                fs_script(c, EA_FILE_PLATFORM_OPEN, &[r.next_u32() % 2]);
                fs_script(
                    c,
                    BIG_FILE_FIND_ENTRY,
                    &[[0u32, 1][(r.next_u32() % 2) as usize], 1],
                );
                fs_script(c, STRCMP, &[[0u32, 1][(r.next_u32() % 2) as usize], 0]);
                c.g[A0][0] = if mode == 0 { 0 } else { reqs[0] as u64 };
            },
            map,
            &[],
        );
    }

    // -- EAFile_Startup / EAFile_Init / EAFile_CalcMemSize ------------------------------------

    /// Branches: started already (0), not (the allocator called with the sized request).
    #[test]
    fn startup_matches() {
        let (_, typed) = with_v0!(ssx3_game_base::difftest::fakes::deleted_body, adapt_startup);
        fakes::boundary_mapped(
            typed,
            12,
            &|c, seed| {
                let mut r = base_fs(c, seed, 0x3dcbd8, 0x003d_cbd8);
                c.bus.write32(OPT_ALLOC, fakes::FAKE + 0x20);
                if seed % 3 == 0 {
                    c.bus.write32(FS_MAXOPS, 1 + r.next_u32() % 9);
                }
                c.bus.write32(FS_MEM, 0x1111);
                c.g[A0][0] = (r.next_u32() % 3) as u64;
                c.g[A1][0] = (r.next_u32() % 3) as u64;
                c.g[A2][0] = (r.next_u32() % 3) as u64;
            },
            map,
            &[],
        );
    }

    /// Branches: started (0); each of the three counts zero (defaults) or given; the CD layer
    /// enabled or not (the directory table's area after the handle slots).
    #[test]
    fn init_matches() {
        let (_, typed) = with_v0!(ssx3_game_base::difftest::fakes::deleted_body, adapt_init);
        fakes::boundary_mapped(
            typed,
            64,
            &|c, seed| {
                let mut r = base_fs(c, seed, 0x3dcc88, 0x003d_cc88);
                if seed % 16 == 15 {
                    c.bus.write32(FS_MAXOPS, 3);
                }
                c.bus
                    .write32(SET_CD_ENABLED, [0, 2][(seed / 2 % 2) as usize]);
                c.g[A0][0] = if seed % 2 == 0 {
                    0
                } else {
                    (3 + r.next_u32() % 9) as u64
                };
                c.g[A1][0] = if seed / 4 % 2 == 0 {
                    0
                } else {
                    (50 + r.next_u32() % 99) as u64
                };
                c.g[A2][0] = if seed / 8 % 2 == 0 {
                    0
                } else {
                    (2 + r.next_u32() % 9) as u64
                };
                c.g[A3][0] = (FX + 0x1_0000 + 0x100 * (seed % 4)) as u64;
            },
            map,
            &[],
        );
    }

    #[test]
    fn calc_mem_size_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_calc_mem_size
        );
        fakes::boundary_mapped(
            typed,
            48,
            &|c, seed| {
                let mut r = base_fs(c, seed, 0x3dcd98, 0x003d_cd98);
                c.bus.write32(SET_NAMELEN, r.next_u32() % 0x100);
                let pick = |r: &mut Rng, k: u32| -> u64 {
                    if seed / k % 2 == 0 {
                        0
                    } else {
                        (r.next_u32() % 5000) as u64
                    }
                };
                c.g[A0][0] = pick(&mut r, 1);
                c.g[A1][0] = pick(&mut r, 2);
                c.g[A2][0] = pick(&mut r, 4);
            },
            map,
            &[],
        );
    }

    // -- EAFile_GetRequestStatus / Result / Bytes ---------------------------------------------

    /// A pool whose slot 2 is live (serial 0x123, status/error/user data set); the argument is
    /// the live handle, the handle of a stale serial, a handle of another slot, or null.
    fn request_handle_setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = base_fs(c, seed, entry as u64, entry);
        fs_pool(c, 4, 3);
        let slot = FX_OPS + 2 * OP_SIZE;
        c.bus.write32(slot, op_word(2, 4, 0x123));
        c.bus.write32(slot + OP_STATUS, r.next_u32());
        c.bus.write32(slot + OP_ERROR, r.next_u32());
        c.bus.write32(slot + OP_USERDATA, r.next_u32());
        let word = [
            op_word(2, 4, 0x123),
            op_word(2, 4, 0x124),
            op_word(2, 7, 0x1_0123),
            op_word(3, 4, 0x103),
            0,
            op_word(0, 0, 0),
        ][(seed % 6) as usize];
        c.g[A0][0] = sx(word);
    }

    #[test]
    fn get_request_status_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_get_request_status
        );
        fakes::boundary_mapped(
            typed,
            12,
            &|c, seed| request_handle_setup(c, seed, 0x003d_ce90),
            map,
            &[],
        );
    }

    #[test]
    fn get_request_result_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_get_request_result
        );
        fakes::boundary_mapped(
            typed,
            12,
            &|c, seed| request_handle_setup(c, seed, 0x003d_cf10),
            map,
            &[],
        );
    }

    #[test]
    fn get_request_bytes_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_get_request_bytes
        );
        fakes::boundary_mapped(
            typed,
            12,
            &|c, seed| request_handle_setup(c, seed, 0x003d_cf40),
            map,
            &[],
        );
    }

    // -- EAFile_SetRequestPriority ------------------------------------------------------------

    /// Branches: a null, stale or live handle; fewer than two requests queued; the request being
    /// served, busy, or the priority unchanged (all just the store); the request first in the
    /// chain, in the middle, last, or not in the chain at all; the new place first, in the
    /// middle, last (behind equal priorities).
    #[test]
    fn set_request_priority_matches() {
        fakes::boundary_mapped(
            adapt_set_request_priority,
            640,
            &|c, seed| {
                let mut r = base_fs(c, seed, 0x3dcfc0, 0x003d_cfc0);
                fs_pool(c, 4, 3);
                let target = r.next_u32() % 4;
                // The chain: a random order of 2 to 4 of the slots.
                let mut order = [0u32, 1, 2, 3];
                for i in (1..4).rev() {
                    order.swap(i, (r.next_u32() % (i as u32 + 1)) as usize);
                }
                let len = 2 + (r.next_u32() % 3) as usize;
                for (k, &i) in order.iter().enumerate() {
                    let slot = FX_OPS + OP_SIZE * i;
                    c.bus.write32(slot + OP_PRIORITY, 1 + r.next_u32() % 4);
                    let next = if k + 1 < len {
                        FX_OPS + OP_SIZE * order[k + 1]
                    } else {
                        0
                    };
                    c.bus
                        .write32(slot + OP_NEXT, if k < len { next } else { 0 });
                    c.bus
                        .write32(slot + OP_STATUS, (r.next_u32() % 8 == 0) as u32);
                }
                c.bus.write32(FS_QHEAD, FX_OPS + OP_SIZE * order[0]);
                c.bus.write32(
                    FS_QUEUED,
                    if r.next_u32() % 6 == 0 { 1 } else { len as u32 },
                );
                c.bus.write32(
                    FS_EXEC,
                    if r.next_u32() % 6 == 0 {
                        FX_OPS + OP_SIZE * target
                    } else {
                        0
                    },
                );
                let slot = FX_OPS + OP_SIZE * target;
                let old = rw_peek(c, slot + OP_PRIORITY);
                let handle = match r.next_u32() % 8 {
                    0 => 0,
                    1 => op_word(target, 0, 0x1_0000),
                    _ => op_word(target, 0, 0x100 + target),
                };
                c.g[A0][0] = sx(handle);
                c.g[A1][0] = if r.next_u32() % 6 == 0 {
                    old as u64
                } else {
                    (1 + r.next_u32() % 4) as u64
                };
            },
            map,
            &[],
        );
    }

    /// A word of the machine's RAM, for fixtures.
    fn rw_peek(c: &mut Cpu, a: u32) -> u32 {
        c.bus.read32(a)
    }

    // -- EAFile_CancelRequest -----------------------------------------------------------------

    /// Branches: a null, stale or live handle; the types close (3) and delete-big (10) (refused,
    /// 10) and any other (cancelled flag set, the slot).
    #[test]
    fn cancel_request_matches() {
        const TYPES: [u32; 6] = [3, 10, 4, 2, 9, 0];
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_cancel_request
        );
        fakes::boundary_mapped(
            typed,
            36,
            &|c, seed| {
                let mut r = base_fs(c, seed, 0x3dd148, 0x003d_d148);
                fs_pool(c, 4, 3);
                let ty = TYPES[(seed % 6) as usize];
                let slot = FX_OPS + OP_SIZE;
                c.bus.write32(slot, op_word(1, ty, 0x321));
                c.bus.write32(slot + OP_CANCELLED, r.next_u32() % 2);
                let word = match seed / 6 % 6 {
                    0 | 1 | 2 => op_word(1, ty, 0x321),
                    3 => op_word(1, ty, 0x322),
                    4 => 0,
                    _ => op_word(1, ty ^ 1, 0x321),
                };
                c.g[A0][0] = sx(word);
            },
            map,
            &[],
        );
    }

    // -- EAFile_WaitRequest -------------------------------------------------------------------

    /// Branches: a null or stale handle (-3), a request done at entry, a wait ended by a yield
    /// (the calling thread not current) or by the timer callbacks (current) after one or two
    /// rounds, and a handle that goes stale during a round (-3).
    #[test]
    fn wait_request_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_wait_request
        );
        fakes::boundary_mapped(
            typed,
            48,
            &|c, seed| {
                let mut r = base_fs(c, seed, 0x3dd1d8, 0x003d_d1d8);
                fs_pool(c, 4, 3);
                let slot = FX_OPS + 2 * OP_SIZE;
                let word = op_word(2, 4, 0x123);
                c.bus.write32(slot, word);
                c.bus.write32(slot + OP_STATUS, 0);
                let case = seed % 8;
                let arg = match case {
                    0 => 0,
                    1 => op_word(2, 4, 0x124),
                    _ => word,
                };
                let current = [0u32, 1][(case % 2) as usize];
                fs_script(c, EA_THREAD_IS_CURRENT, &[current]);
                let callee = if current == 1 {
                    EA_TIMER_SERVICE_CALLBACKS
                } else {
                    EA_THREAD_YIELD
                };
                let nth = 1 + seed / 8 % 2;
                match case {
                    2 => c.bus.write32(slot + OP_STATUS, 1 + r.next_u32() % 3),
                    3 | 4 | 5 => side(c, callee, nth, slot + OP_STATUS, 1 + r.next_u32() % 3),
                    6 | 7 => side(c, callee, nth, slot, op_word(2, 4, 0x125)),
                    _ => {}
                }
                c.g[A0][0] = sx(arg);
            },
            map,
            &[],
        );
    }

    // -- EAFile_QueueExists / QueueWrite / QueueGetSize / QueueNop ----------------------------

    /// Branches: a file handle available or not (error 2, signal).
    #[test]
    fn queue_exists_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_queue_exists
        );
        fakes::boundary_mapped(
            typed,
            16,
            &|c, seed| {
                let mut r = base_fs(c, seed, 0x3dd438, 0x003d_d438);
                if seed % 4 == 0 {
                    fs_script(c, EA_FILE_ALLOC_FILE_HANDLE, &[0]);
                }
                c.g[A0][0] = FX_MISC as u64;
                c.g[A1][0] = sx(r.next_u32());
                c.g[A2][0] = sx(r.next_u32());
            },
            map,
            &[],
        );
    }

    /// Branches: a null file (error 6, signal) or a file.
    #[test]
    fn queue_write_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_queue_write
        );
        fakes::boundary_mapped(
            typed,
            16,
            &|c, seed| {
                let mut r = base_fs(c, seed, 0x3dd720, 0x003d_d720);
                c.g[A0][0] = if seed % 4 == 0 { 0 } else { FX_HANDLES as u64 };
                c.g[A1][0] = (r.next_u32() % 0x1000) as u64;
                c.g[A2][0] = FX_MISC as u64;
                c.g[A3][0] = (r.next_u32() % 0x1000) as u64;
                c.g[T0][0] = sx(r.next_u32());
                c.g[T1][0] = sx(r.next_u32());
            },
            map,
            &[],
        );
    }

    /// Branches: a file (complete at once with its length) or a null file (error 6, signal).
    #[test]
    fn queue_get_size_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_queue_get_size
        );
        fakes::boundary_mapped(
            typed,
            16,
            &|c, seed| {
                let mut r = base_fs(c, seed, 0x3dd7e0, 0x003d_d7e0);
                c.bus.write32(FX_HANDLES + H_LENGTH, r.next_u32());
                c.g[A0][0] = if seed % 4 == 0 { 0 } else { FX_HANDLES as u64 };
                c.g[A1][0] = sx(r.next_u32());
                c.g[A2][0] = sx(r.next_u32());
            },
            map,
            &[],
        );
    }

    #[test]
    fn queue_nop_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_queue_nop
        );
        fakes::boundary_mapped(
            typed,
            8,
            &|c, seed| {
                let mut r = base_fs(c, seed, 0x3dd878, 0x003d_d878);
                c.g[A0][0] = sx(r.next_u32());
                c.g[A1][0] = sx(r.next_u32());
                c.g[A2][0] = sx(r.next_u32());
            },
            map,
            &[],
        );
    }

    // -- EAFile_OnBigHeaderRead / EAFile_OnBigOpened ------------------------------------------

    /// The pool with a finished read in slot 2 (file handle, priority), an archive record whose
    /// buffer holds 0x800 bytes, its add operation, and the allocator options (fakes).
    fn big_setup(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut r = base_fs(c, seed, entry as u64, entry);
        fs_pool(c, 4, 3);
        c.bus.write32(OPT_ALLOC, fakes::FAKE + 0x30);
        c.bus.write32(OPT_FREE, fakes::FAKE + 0x40);
        let slot = FX_OPS + 2 * OP_SIZE;
        c.bus.write32(slot, op_word(2, 4, 0x123));
        c.bus.write32(slot + OP_HANDLE, FX_HANDLES + H_SIZE);
        c.bus.write32(slot + OP_PRIORITY, r.next_u32() % 9);
        let big = FX_BIGS;
        c.bus.write32(big + BIG_HEADER, FX_HEADERS);
        c.bus.write32(big + BIG_HEADERSIZE, 0x800);
        c.bus.write32(big + BIG_MEMFLAGS, r.next_u32());
        c.bus.write32(big + BIG_HANDLE, 0);
        c.bus.write32(big + BIG_FOP, FX_REQS);
        c.bus.write32(big + BIG_NEXT, 0);
        c.bus
            .write32(FS_BIGLIST, if seed % 2 == 0 { 0 } else { FX_BIGS + 0x18 });
        c.g[A0][0] = sx(op_word(2, 4, 0x123));
        c.g[A2][0] = big as u64;
        r
    }

    /// Branches: the header type known or not (the buffer freed), the header's size within the
    /// buffer (equal or smaller: linked into the open list and the add operation run) or larger
    /// (the buffer freed and replaced, the header read again with this callback, `t0`/`t1` logged).
    #[test]
    fn on_big_header_read_matches() {
        fakes::boundary_mapped(
            adapt_on_big_header_read,
            24,
            &|c, seed| {
                big_setup(c, seed, 0x003d_d8e8);
                fs_script(c, BIG_FILE_GET_TYPE, &[(seed / 2 % 2) as u32]);
                fs_script(
                    c,
                    BIG_FILE_GET_HEADER_SIZE,
                    &[[0x400u32, 0x800, 0x1000][(seed / 4 % 3) as usize]],
                );
                c.g[A1][0] = (seed % 3) as u64;
            },
            map,
            &[],
        );
    }

    /// Branches: the open succeeded (status 1: the read of 0x800 bytes with the callback set;
    /// `t0`/`t1` logged) or not (error 4 on the add operation, which runs).
    #[test]
    fn on_big_opened_matches() {
        fakes::boundary_mapped(
            adapt_on_big_opened,
            12,
            &|c, seed| {
                big_setup(c, seed, 0x003d_da10);
                c.g[A1][0] = [1u64, 1, 0, 2, 0xffff_ffff, 4][(seed % 6) as usize];
            },
            map,
            &[],
        );
    }

    // =========================================================================================
    // The synchronous wrappers, the mount list, the settings and the chunked transfer
    // (`target/gate/native/n3/list-n3-w2-eafile.txt`). Same fakes as the request layer above
    // ([`base_fs`]), plus the queue, wait and file calls these functions make. A second side
    // effect ([`FS_SIDE2`], [`side2`]) lets a fixture end a wait loop that watches two words.
    // =========================================================================================

    const FS_SIDE2: u32 = GATE + 0x60;

    /// The `nth` call (1-based) of `callee` also writes `value` at `at` (a second one).
    fn side2(c: &mut Cpu, callee: u32, nth: u32, at: u32, value: u32) {
        c.bus.write32(FS_SIDE2, callee);
        c.bus.write32(FS_SIDE2 + 4, nth);
        c.bus.write32(FS_SIDE2 + 8, at);
        c.bus.write32(FS_SIDE2 + 12, value);
        c.bus.write32(FS_SIDE2 + 16, 0);
    }

    macro_rules! hook_w2 {
        ($(($addr:literal, $slot:path)),* $(,)?) => {
            fn hook_w2() {
                $( fakes::hook(ssx3_game_base::ports::named(stringify!($slot)), gated_fs::<$addr>); )*
            }
        };
    }

    hook_w2! {
        (0x003d_d4e8, ssx3_ee::s14::OVERRIDE_003DD4E8),
        (0x003d_d5a0, ssx3_ee::s14::OVERRIDE_003DD5A0),
        (0x003d_d438, ssx3_ee::s14::OVERRIDE_003DD438),
        (0x003d_d7e0, ssx3_ee::s14::OVERRIDE_003DD7E0),
        (0x003d_dac0, ssx3_ee::s14::OVERRIDE_003DDAC0),
        (0x003d_dc30, ssx3_ee::s14::OVERRIDE_003DDC30),
        (0x003d_d1d8, ssx3_ee::s14::OVERRIDE_003DD1D8),
        (0x003d_ce90, ssx3_ee::s14::OVERRIDE_003DCE90),
        (0x003d_eb50, ssx3_ee::s14::OVERRIDE_003DEB50),
        (0x003d_ebf0, ssx3_ee::s14::OVERRIDE_003DEBF0),
        (0x003d_ecf8, ssx3_ee::s14::OVERRIDE_003DECF8),
        (0x003d_eca0, ssx3_ee::s14::OVERRIDE_003DECA0),
        (0x003d_ee18, ssx3_ee::s14::OVERRIDE_003DEE18),
        (0x003d_ddf0, ssx3_ee::s14::OVERRIDE_003DDDF0),
    }

    /// [`base_fs`] with this list's extra fakes open.
    fn base_w2(c: &mut Cpu, seed: u32, salt: u64, entry: u32) -> Rng {
        let r = base_fs(c, seed, salt, entry);
        hook_w2();
        c.bus.write32(FS_SIDE2, 0);
        r
    }

    /// `n` archive records (a chain from `FS_BIGLIST`; none: an empty list): record `k` has the
    /// header buffer `FX_HEADERS + 0x100 k` and the file handle `FX_HANDLES + H_SIZE k`.
    fn bigs(c: &mut Cpu, n: u32) {
        for k in 0..n {
            let node = FX_BIGS + 0x40 * k;
            c.bus.write32(node + BIG_HEADER, FX_HEADERS + 0x100 * k);
            c.bus.write32(node + BIG_HANDLE, FX_HANDLES + H_SIZE * k);
            c.bus.write32(
                node + BIG_NEXT,
                if k + 1 < n {
                    FX_BIGS + 0x40 * (k + 1)
                } else {
                    0
                },
            );
        }
        c.bus.write32(FS_BIGLIST, if n > 0 { FX_BIGS } else { 0 });
    }

    // -- EAFile_QueueSignalStub, EAFile_SetPriority, EAFile_CallWithPriority --------------------

    #[test]
    fn queue_signal_stub_matches() {
        fakes::boundary_mapped(
            adapt_queue_signal_stub,
            4,
            &|c, seed| {
                base_w2(c, seed, 0x3de668, 0x003d_e668);
            },
            map,
            &[],
        );
    }

    /// The limit word set, the queue run once.
    #[test]
    fn set_priority_matches() {
        fakes::boundary_mapped(
            adapt_set_priority,
            8,
            &|c, seed| {
                let mut r = base_w2(c, seed, 0x3dde50, 0x003d_de50);
                c.bus.write32(FS_MINPRIO, r.next_u32());
                c.g[A0][0] = sx(r.next_u32());
            },
            map,
            &[],
        );
    }

    /// The function called with the priority and the argument, the limit restored (compared
    /// through RAM: the old limit is random), the queue run, the function's result returned.
    #[test]
    fn call_with_priority_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_call_with_priority
        );
        fakes::boundary_mapped(
            typed,
            8,
            &|c, seed| {
                let mut r = base_w2(c, seed, 0x3dddf0, 0x003d_ddf0);
                c.bus.write32(FS_MINPRIO, r.next_u32());
                c.g[A0][0] = (fakes::FAKE + 0x50) as u64;
                c.g[A1][0] = sx(r.next_u32());
                c.g[A2][0] = (r.next_u32() % 0x20) as u64;
                c.g[A3][0] = sx(r.next_u32());
            },
            map,
            &[],
        );
    }

    // -- EAFile_SetRootPath / GetRootPath -----------------------------------------------------

    /// Branches (kind = seed % 5): the CD prefix with only the host available (ignored), with
    /// the CD available (system 1, prefix skipped); the host's name with the host unavailable
    /// (ignored) and available (system 2, name skipped); neither prefix. Then (seed / 5 % 4):
    /// the directory full (byte 0xff set), empty, ending in a slash, not ending in one (the
    /// slash appended).
    #[test]
    fn set_root_path_matches() {
        fakes::boundary_mapped(
            adapt_set_root_path,
            40,
            &|c, seed| {
                let mut r = base_w2(c, seed, 0x3dde78, 0x003d_de78);
                let kind = seed % 5;
                let tail = seed / 5 % 4;
                let device = DATA + 0x7000;
                let str_i = DATA + 0x7040;
                let path = DATA + 0x7080;
                put(c, device, b"host0:\0");
                put(c, str_i, b"cd:\0");
                put(c, path, b"cd:dir\0");
                c.bus.write32(SET_DEVICE, device);
                c.bus.write32(SET_STR_I, str_i);
                c.bus.write32(SET_CURRENT, r.next_u32());
                c.bus
                    .write32(SET_AVAILABLE, [2u32, 1, 1, 2, 3][kind as usize]);
                script(
                    c,
                    STRNCMP,
                    match kind {
                        0 | 1 => &[0][..],
                        2 | 3 => &[1, 0][..],
                        _ => &[1, 1][..],
                    },
                );
                let len = [0u32, 0, 5, 5][tail as usize];
                script(c, STRLEN, &[6, len]);
                put(c, CURRENT_DIR, &[b'a'; 0x100]);
                c.bus
                    .write8(CURRENT_DIR + 0xff, if tail == 0 { b'x' } else { 0 });
                c.bus
                    .write8(CURRENT_DIR + 4, if tail == 2 { b'/' } else { b'a' });
                c.g[A0][0] = path as u64;
            },
            map,
            &[],
        );
    }

    #[test]
    fn get_root_path_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_get_root_path
        );
        fakes::boundary_mapped(
            typed,
            4,
            &|c, seed| {
                base_w2(c, seed, 0x3ddf80, 0x003d_df80);
                c.g[A0][0] = (DATA + 0x7000) as u64;
            },
            map,
            &[],
        );
    }

    // -- EAFile_ParseBigPath ------------------------------------------------------------------

    /// Plain/any/named paths, platform and archive success/failure, empty files, whole-register
    /// null tests, live handle reads, and outputs aliasing the path/list/link/null address.
    /// Close observes the size store and may overwrite it; the adapter must not store it again.
    #[test]
    fn parse_big_path_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_parse_big_path
        );
        fakes::boundary_mapped(
            typed,
            48,
            &|c, seed| {
                parse_result_fixture(c, seed % 32, 0x003d_e4d0);
                let out = match seed {
                    32..=35 => PATH,
                    36..=39 => FS_BIGLIST,
                    40..=43 => FX_BIGS + BIG_NEXT,
                    44..=47 => 0,
                    _ => FX_MISC + 0x300,
                };
                if out == FX_MISC + 0x300 || out == 0 {
                    c.bus.write32(out, 0xfeed_face);
                }
                let fixture = c.state::<ResultFixture>();
                fixture.out = Some(out);
                fixture.change_out = seed / 4 == 7;
                c.g[A2][0] = out as u64;
            },
            result_map,
            &[],
        );
    }

    // -- EAFile_GetSettings / SetSettings -----------------------------------------------------

    /// Branches: the caller's structure of 0x10 or 0x24 bytes (not cleared) or 0x25 or 0x30
    /// (cleared first); the use-disc word 0, 1 or all ones.
    #[test]
    fn get_settings_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_get_settings
        );
        fakes::boundary_mapped(
            typed,
            12,
            &|c, seed| {
                let mut r = base_w2(c, seed, 0x3de928, 0x003d_e928);
                let out = FX_MISC + 0x800;
                c.bus
                    .write32(out, [0x24u32, 0x30, 0x10, 0x25][(seed % 4) as usize]);
                c.bus.write32(SET_ROOT, r.next_u32());
                c.bus.write32(SET_NAMELEN, r.next_u32());
                c.bus.write32(
                    SET_USE_DISC,
                    [0u32, 1, 0xffff_ffff][(seed / 4 % 3) as usize],
                );
                c.bus.write32(SET_DEVICE, r.next_u32());
                for w in 0..8 {
                    c.bus.write32(OPT_BASE + 4 * w, r.next_u32());
                }
                c.g[A0][0] = out as u64;
            },
            map,
            &[],
        );
    }

    mod settings_value {
        use super::*;

        const SETTINGS_GATE: u32 = GATE + 0x6000;
        const SETTINGS_MAGIC: u32 = 0x6561_0013;
        const OUT: u32 = SETTINGS_GATE + 0x100;

        #[derive(Default)]
        struct SettingsMemoryFixture {
            unbounded_copy_size: Option<u32>,
        }

        /// The real clear and copy (their ports, as the slot held them), except that a copy of
        /// an unbounded size unwinds.
        fn real_memory<const A: u32>(c: &mut Cpu) {
            let port = |c: &mut Cpu| fakes::fall_back(c);
            if c.bus.read32(SETTINGS_GATE) != SETTINGS_MAGIC {
                return port(c);
            }
            match A {
                EA_MEM_ZERO => port(c),
                EA_MEM_COPY => {
                    let unbounded_size = c.state::<SettingsMemoryFixture>().unbounded_copy_size;
                    if let Some(size) = unbounded_size {
                        assert!((size as i32) < 0);
                        assert_eq!([arg(c, 0), arg(c, 1), arg(c, 2)], [OUT, OPT_BASE, size]);
                        c.bus.write32(OUT, 0xcafe_babe);
                        let ra = c.g[RA][0] as u32;
                        fakes::fake(c, EA_MEM_COPY, ra);
                        c.pc = 0xdead_0000;
                    } else {
                        port(c);
                    }
                }
                _ => unreachable!(),
            }
        }

        fn fixture(c: &mut Cpu, seed: u32) {
            let mut r = base_w2(c, seed, 0x003d_e928_0013, 0x003d_e928);
            fakes::hook(0x003e_6220, real_memory::<EA_MEM_ZERO>);
            fakes::hook(0x003e_6574, real_memory::<EA_MEM_COPY>);
            c.bus.write32(GATE, 0);
            c.bus.write32(GATE_FS, 0);
            c.bus.write32(SETTINGS_GATE, SETTINGS_MAGIC);
            *c.state::<SettingsMemoryFixture>() = SettingsMemoryFixture::default();
            for i in 0..0x20 {
                c.bus.write32(OPT_BASE + 4 * i, r.next_u32());
                c.bus.write32(OUT + 4 * i, 0xfeed_face);
            }
            c.bus.write32(SET_ROOT, r.next_u32());
            c.bus.write32(SET_DEVICE, r.next_u32());
            c.bus.write32(SET_NAMELEN, r.next_u32());
            c.bus
                .write32(SET_USE_DISC, [0, 1, u32::MAX][seed as usize % 3]);
        }

        fn words(value: FileSettings) -> [u32; 9] {
            [
                value.size,
                value.malloc,
                value.free,
                value.media_mode,
                value.name_length,
                value.use_disc,
                value.root,
                value.device,
                value.builtin_files,
            ]
        }

        /// Both the AV caller's 32-byte prefix and the complete 36-byte options, including
        /// arbitrary stored size/allocator/free words and all forms of the live disc flag.
        #[test]
        fn owned_settings_match_pointer_copy() {
            let mut c = crate::difftest::fresh();
            for seed in 0..6 {
                fixture(&mut c, seed);
                let expected_root = c.bus.read32(SET_ROOT);
                let expected_device = c.bus.read32(SET_DEVICE);
                let expected_name_length = c.bus.read32(SET_NAMELEN);
                let requested = if seed < 3 { 0x20 } else { 0x24 };
                c.bus.write32(OUT, requested);
                assert_eq!(ea_file_get_settings(&mut c, OUT).unwrap(), 1);
                let copied: Vec<_> = (0..requested / 4)
                    .map(|i| c.bus.read32(OUT + 4 * i))
                    .collect();
                let refreshed: [u32; 9] =
                    std::array::from_fn(|i| c.bus.read32(OPT_BASE + 4 * i as u32));

                fixture(&mut c, seed);
                let value = ea_file_get_settings_value(&mut c);
                assert_eq!(&words(value)[..copied.len()], copied.as_slice());
                assert_eq!(words(value), refreshed);
                assert_eq!(value.root, expected_root);
                assert_eq!(value.device, expected_device);
                assert_eq!(value.name_length, expected_name_length);
                assert_eq!(value.use_disc, (seed % 3 != 0) as u32);
                assert_eq!(c.bus.read32(OUT), 0xfeed_face);
            }
        }

        #[test]
        fn owned_settings_refresh_at_each_query_and_remain_owned() {
            let mut c = crate::difftest::fresh();
            fixture(&mut c, 0);
            let first = ea_file_get_settings_value(&mut c);
            c.bus.write32(SET_ROOT, first.root ^ u32::MAX);
            c.bus.write32(SET_DEVICE, first.device ^ u32::MAX);
            c.bus.write32(SET_NAMELEN, first.name_length ^ u32::MAX);
            c.bus.write32(SET_USE_DISC, u32::MAX);
            c.bus.write32(OPT_FREE, first.free ^ u32::MAX);
            let second = ea_file_get_settings_value(&mut c);
            c.bus.write32(OUT, 0x20);
            assert_eq!(ea_file_get_settings(&mut c, OUT).unwrap(), 1);
            let copied: [u32; 8] = std::array::from_fn(|i| c.bus.read32(OUT + 4 * i as u32));
            assert_eq!(&words(second)[..8], &copied);
            assert_eq!(second.root, !first.root);
            assert_eq!(second.device, !first.device);
            assert_eq!(second.name_length, !first.name_length);
            assert_eq!(second.free, !first.free);
            assert_eq!((first.use_disc, second.use_disc), (0, 1));
        }

        /// Real clears/copies: bounded sizes, partial copies, options/source
        /// overlap, and outputs aliasing live settings that the clear must precede.
        #[test]
        fn pointer_settings_preserve_sizes_and_alias_order() {
            const CASES: [(u32, u32); 14] = [
                (OUT, 0),
                (OUT, 1),
                (OUT, 0x1f),
                (OUT, 0x20),
                (OUT, 0x24),
                (OUT, 0x25),
                (OUT, 0x30),
                (OPT_BASE, 0x20),
                (OPT_BASE, 0x30),
                (OPT_MALLOC, 0x20),
                (SET_ROOT, 0x30),
                (SET_DEVICE, 0x30),
                (SET_NAMELEN, 0x20),
                (SET_USE_DISC, 0x25),
            ];
            let (_, typed) = with_v0!(
                ssx3_game_base::difftest::fakes::deleted_body,
                adapt_get_settings
            );
            fakes::boundary_mapped(
                typed,
                CASES.len() as u32,
                &|c, seed| {
                    fixture(c, seed);
                    let (out, size) = CASES[seed as usize % CASES.len()];
                    c.bus.write32(out, size);
                    c.g[A0][0] = sx(out);
                },
                map,
                &[],
            );
        }

        /// Enormous counts run away in the real copy oracle. Stop at an unwinding copy
        /// callback instead, checking the exact forwarded count and its preserved output.
        #[test]
        fn pointer_settings_forward_unbounded_sizes_until_copy_unwinds() {
            fn assert_unwound(c: &mut Cpu) {
                assert_eq!(c.pc, 0xdead_0000);
                assert_eq!(c.bus.read32(OUT), 0xcafe_babe);
            }
            fn typed(c: &mut Cpu) {
                adapt_get_settings(c);
                assert_unwound(c);
            }
            fakes::boundary_mapped(
                typed,
                2,
                &|c, seed| {
                    fixture(c, seed);
                    let size = [0x8000_0000, u32::MAX][seed as usize % 2];
                    c.state::<SettingsMemoryFixture>().unbounded_copy_size = Some(size);
                    c.bus.write32(OUT, size);
                    c.g[A0][0] = sx(OUT);
                },
                map,
                &[],
            );
        }
    }

    /// Branches: the given structure of 0x10 or 0x20 bytes (the options cleared first) or 0x24
    /// or 0x30 bytes.
    #[test]
    fn set_settings_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_set_settings
        );
        fakes::boundary_mapped(
            typed,
            8,
            &|c, seed| {
                let mut r = base_w2(c, seed, 0x3de9b8, 0x003d_e9b8);
                let settings = FX_MISC + 0x900;
                for w in 0..12 {
                    c.bus.write32(settings + 4 * w, r.next_u32());
                }
                c.bus
                    .write32(settings, [0x20u32, 0x24, 0x30, 0x10][(seed % 4) as usize]);
                for w in 0..8 {
                    c.bus.write32(OPT_BASE + 4 * w, r.next_u32());
                }
                c.g[A0][0] = settings as u64;
            },
            map,
            &[],
        );
    }

    // -- EAFile_OnChunkTransferred ------------------------------------------------------------

    /// Branches: a status other than 1 (0, 2); status 1 with the chunk moved in full and
    /// nothing left, moved short (the rest dropped), more left within one chunk or above 0x8000
    /// (the next chunk started: through the job's function, `t0`/`t1` logged; its callback set,
    /// or the function giving no request: the rest dropped), exactly 0x8000 left, and the
    /// remainder gone negative.
    #[test]
    fn on_chunk_transferred_matches() {
        // status, bytes moved, the chunk asked for, bytes remaining, the next request.
        const CASES: [(u32, u32, u32, u32, u32); 10] = [
            (0, 0x100, 0x100, 0x500, 1),
            (2, 0x100, 0x100, 0x500, 1),
            (1, 0x100, 0x100, 0x100, 1),
            (1, 0x80, 0x100, 0x1000, 1),
            (1, 0x100, 0x100, 0x300, 1),
            (1, 0x100, 0x100, 0x1_0000, 1),
            (1, 0x100, 0x100, 0x300, 0),
            (1, 0x100, 0x100, 0x80, 1),
            (1, 0x100, 0x100, 0x8100, 1),
            (1, 0x100, 0x100, 0x8101, 1),
        ];
        fakes::boundary_mapped(
            adapt_on_chunk_transferred,
            30,
            &|c, seed| {
                let mut r = base_w2(c, seed, 0x3dea48, 0x003d_ea48);
                let (status, moved, chunk, remaining, next) = CASES[(seed % 10) as usize];
                let job = FX_MISC + 0x400;
                c.bus.write32(job + J_PRIORITY, r.next_u32());
                c.bus.write32(job + J_FILE, r.next_u32());
                c.bus.write32(job + J_OFFSET, r.next_u32());
                c.bus.write32(job + J_REMAINING, remaining);
                c.bus.write32(job + J_DONE, r.next_u32());
                c.bus.write32(job + J_CHUNK, chunk);
                c.bus.write32(job + J_BUFFER, r.next_u32());
                c.bus.write32(job + J_FN, EA_FILE_QUEUE_READ);
                c.bus.write32(job + J_REQUEST, r.next_u32());
                fs_script(c, EA_FILE_RELEASE_REQUEST, &[moved]);
                fs_script(c, EA_FILE_QUEUE_READ, &[next]);
                c.g[A0][0] = sx(r.next_u32());
                c.g[A1][0] = status as u64;
                c.g[A2][0] = job as u64;
            },
            map,
            &[],
        );
    }

    // -- EAFile_TransferChunked / EAFile_Read -------------------------------------------------

    /// Branches: the byte count 0x100, above 0x8000 (the first chunk clamped), 0 or negative;
    /// the chunk function giving no request (no wait), or a request that the wait loop sees
    /// complete at its first or second round (both job words cleared by the wait). The chunk
    /// function is `EAFile_QueueRead`, so `t0` and `t1` (the job in the frame) are logged.
    #[test]
    fn transfer_chunked_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_transfer_chunked
        );
        fakes::boundary_mapped(
            typed,
            24,
            &|c, seed| {
                let mut r = base_w2(c, seed, 0x3deb50, 0x003d_eb50);
                let bytes = [0x100u32, 0x9000, 0, -5i32 as u32][(seed % 4) as usize];
                let mode = seed / 4 % 3;
                let job = SP - 0x40;
                fs_script(c, EA_FILE_QUEUE_READ, &[if mode == 0 { 0 } else { 0x1234 }]);
                if mode != 0 {
                    side(c, EA_FILE_WAIT_REQUEST, mode, job + J_REMAINING, 0);
                    side2(c, EA_FILE_WAIT_REQUEST, mode, job + J_REQUEST, 0);
                }
                c.g[A0][0] = sx(r.next_u32());
                c.g[A1][0] = sx(r.next_u32());
                c.g[A2][0] = sx(r.next_u32());
                c.g[A3][0] = sx(bytes);
                c.g[T0][0] = sx(r.next_u32());
                c.g[T1][0] = EA_FILE_QUEUE_READ as u64;
            },
            map,
            &[],
        );
    }

    /// The transfer called with `EAFile_QueueRead` as the chunk function and `t0` unchanged
    /// (both logged).
    #[test]
    fn read_matches() {
        let (_, typed) = with_v0!(ssx3_game_base::difftest::fakes::deleted_body, adapt_read);
        fakes::boundary_mapped(
            typed,
            6,
            &|c, seed| {
                let mut r = base_w2(c, seed, 0x3dec60, 0x003d_ec60);
                c.g[A0][0] = sx(r.next_u32());
                c.g[A1][0] = sx(r.next_u32());
                c.g[A2][0] = sx(r.next_u32());
                c.g[A3][0] = sx(r.next_u32());
                c.g[T0][0] = sx(r.next_u32());
            },
            map,
            &[],
        );
    }

    // -- EAFile_Open / EAFile_MountBig --------------------------------------------------------

    /// Fixture of the two functions that wait and report the status: the request queued or not
    /// (seed % 3 == 0: not), its status 1, 0, -2 or 2, a random release result.
    fn status_fixture(c: &mut Cpu, seed: u32, entry: u32, queue: u32) {
        let mut r = base_w2(c, seed, entry as u64, entry);
        fs_script(c, queue, &[if seed % 3 == 0 { 0 } else { 0x40 + seed }]);
        fs_script(
            c,
            EA_FILE_GET_REQUEST_STATUS,
            &[[1u32, 0, -2i32 as u32, 2][(seed / 3 % 4) as usize]],
        );
        fs_script(c, EA_FILE_RELEASE_REQUEST, &[r.next_u32()]);
        c.bus.write32(FX_MISC + 0x20, r.next_u32());
        c.g[A0][0] = (FX_MISC + 0x100) as u64;
        c.g[A1][0] = sx(r.next_u32());
        c.g[A2][0] = sx(r.next_u32());
        c.g[A3][0] = (FX_MISC + 0x20) as u64;
    }

    /// Branches: nothing queued (0 stored), status 1 (success) and others.
    #[test]
    fn open_matches() {
        let (_, typed) = with_v0!(ssx3_game_base::difftest::fakes::deleted_body, adapt_open);
        fakes::boundary_mapped(
            typed,
            12,
            &|c, seed| status_fixture(c, seed, 0x003d_ebf0, EA_FILE_QUEUE_OPEN),
            map,
            &[],
        );
    }

    /// As [`open_matches`], through the mount.
    #[test]
    fn mount_big_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_mount_big
        );
        fakes::boundary_mapped(
            typed,
            12,
            &|c, seed| status_fixture(c, seed, 0x003d_ed50, EA_FILE_QUEUE_MOUNT_BIG),
            map,
            &[],
        );
    }

    fn mount_big_value_fixture(c: &mut Cpu, request: u32, status: u32, handle: u32) {
        base_w2(c, 0, 0x3ded50, 0x003d_ed50);
        fs_script(c, EA_FILE_QUEUE_MOUNT_BIG, &[request]);
        fs_script(c, EA_FILE_GET_REQUEST_STATUS, &[status]);
        fs_script(c, EA_FILE_RELEASE_REQUEST, &[handle]);
    }

    /// No request, success with a zero/nonzero handle, and unsuccessful zero/positive/negative
    /// statuses. The handle is the released value, not a consequence of the success flag.
    #[test]
    fn mount_big_value_results() {
        const CALLS: [u32; 4] = [
            EA_FILE_QUEUE_MOUNT_BIG,
            EA_FILE_WAIT_REQUEST,
            EA_FILE_GET_REQUEST_STATUS,
            EA_FILE_RELEASE_REQUEST,
        ];
        let args = [FX_MISC + 0x100, 0x8000_0007, 0xffff_fff9];
        for (request, status, released, succeeded, handle) in [
            (0, 1, 0x1234, false, 0),
            (0x89, 1, 0, true, 0),
            (0x89, 1, 0xfedc_ba98, true, 0xfedc_ba98),
            (0x89, 0, 0xfedc_ba98, false, 0xfedc_ba98),
            (0x89, 2, 7, false, 7),
            (0x89, (-2i32) as u32, 0xffff_fff9, false, 0xffff_fff9),
        ] {
            let mut c = crate::difftest::fresh();
            mount_big_value_fixture(&mut c, request, status, released);
            assert_eq!(
                ea_file_mount_big_value(&mut c, args[0], args[1], args[2]).unwrap(),
                MountBigResult { succeeded, handle },
                "request {request:#x}, status {status:#x}"
            );
            let calls = fakes::logged_targets(&mut c);
            assert_eq!(calls.as_slice(), &CALLS[..if request == 0 { 1 } else { 4 }]);
            for (i, expected) in args.into_iter().chain([0]).enumerate() {
                let at = fakes::LOG_START + 0x10 + 16 * (A0 + i) as u32;
                assert_eq!(c.bus.read64(at), sx(expected), "queue argument {i}");
            }
            for i in 1..calls.len() as u32 {
                let at = fakes::LOG_START + 0x220 * i + 0x10 + 16 * A0 as u32;
                assert_eq!(c.bus.read64(at), sx(request));
            }
        }
    }

    /// Queue, wait, status and release can each unwind: neither API manufactures a result or
    /// overwrites the unwinding callback's output mutation. Queue failure can also unwind.
    #[test]
    fn mount_big_value_unwinds() {
        const CALLS: [u32; 4] = [
            EA_FILE_QUEUE_MOUNT_BIG,
            EA_FILE_WAIT_REQUEST,
            EA_FILE_GET_REQUEST_STATUS,
            EA_FILE_RELEASE_REQUEST,
        ];
        let out = FX_MISC + 0x20;
        for request in [0, 0x89] {
            for unwind in 0..if request == 0 { 1 } else { 4 } {
                for pointer_api in [false, true] {
                    let mut c = crate::difftest::fresh();
                    mount_big_value_fixture(&mut c, request, 1, 0xfedc_ba98);
                    c.bus.write32(out, 0x1122_3344);
                    side(&mut c, CALLS[unwind as usize], 1, out, 0x5566_7788);
                    c.bus.write32(fakes::LOG_UNWIND_AT, unwind);
                    let unwound = if pointer_api {
                        ea_file_mount_big(&mut c, out, 7, 9, out).is_err()
                    } else {
                        ea_file_mount_big_value(&mut c, out, 7, 9).is_err()
                    };
                    assert!(unwound, "call {unwind}, pointer API {pointer_api}");
                    assert_eq!(c.pc, 0xdead_0000 | unwind << 4);
                    assert_eq!(c.bus.read32(out), 0x5566_7788);
                    assert_eq!(
                        fakes::logged_targets(&mut c).as_slice(),
                        &CALLS[..=unwind as usize]
                    );
                }
            }
        }
    }

    /// Both pointer wrappers alias their output with the release's scripted result: waiting
    /// changes that result, releasing overwrites the output again, then the wrapper must store
    /// the captured handle. Without a request, the queue callback's write must become zero.
    #[test]
    fn queued_status_output_alias_matches() {
        let open = with_v0!(ssx3_game_base::difftest::fakes::deleted_body, adapt_open);
        let mount = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_mount_big
        );
        for ((_, typed), entry, queue) in [
            (open, 0x003d_ebf0, EA_FILE_QUEUE_OPEN),
            (mount, 0x003d_ed50, EA_FILE_QUEUE_MOUNT_BIG),
        ] {
            fakes::boundary_mapped(
                typed,
                12,
                &|c, seed| {
                    status_fixture(c, seed, entry, queue);
                    let out = FS_SCRIPTS + fs_slot(EA_FILE_RELEASE_REQUEST) * 0x40 + 8;
                    c.g[A3][0] = sx(out);
                    if seed % 3 == 0 {
                        side(c, queue, 1, out, 0x1122_3344);
                    } else {
                        side(c, EA_FILE_WAIT_REQUEST, 1, out, 0x8000_0000 | seed);
                        side2(c, EA_FILE_RELEASE_REQUEST, 1, out, 0x5566_7788);
                    }
                },
                map,
                &[],
            );
        }
    }

    // -- EAFile_Close / UnmountBig / Exists / GetSize -----------------------------------------

    /// Fixture of the functions that wait and report the release's result: nothing queued
    /// (seed % 3 == 0), a release result 0, 7 or -1.
    fn result_fixture(c: &mut Cpu, seed: u32, entry: u32, queue: u32) {
        let mut r = base_w2(c, seed, entry as u64, entry);
        fs_script(c, queue, &[if seed % 3 == 0 { 0 } else { 0x40 + seed }]);
        fs_script(
            c,
            EA_FILE_RELEASE_REQUEST,
            &[[0u32, 7, -1i32 as u32][(seed / 3 % 3) as usize]],
        );
        c.g[A0][0] = (FX_MISC + 0x100) as u64;
        c.g[A1][0] = (r.next_u32() % 0x10) as u64;
    }

    /// Branches: nothing queued (0), released nothing (0), released something (1).
    #[test]
    fn close_matches() {
        let (_, typed) = with_v0!(ssx3_game_base::difftest::fakes::deleted_body, adapt_close);
        fakes::boundary_mapped(
            typed,
            9,
            &|c, seed| result_fixture(c, seed, 0x003d_eca0, EA_FILE_QUEUE_CLOSE),
            map,
            &[],
        );
    }

    #[test]
    fn unmount_big_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_unmount_big
        );
        fakes::boundary_mapped(
            typed,
            9,
            &|c, seed| result_fixture(c, seed, 0x003d_edc0, EA_FILE_QUEUE_UNMOUNT_BIG),
            map,
            &[],
        );
    }

    #[test]
    fn exists_matches() {
        let (_, typed) = with_v0!(ssx3_game_base::difftest::fakes::deleted_body, adapt_exists);
        fakes::boundary_mapped(
            typed,
            9,
            &|c, seed| result_fixture(c, seed, 0x003d_ee18, EA_FILE_QUEUE_EXISTS),
            map,
            &[],
        );
    }

    /// Branches: nothing queued (0), the released size returned as it is (0, 7, -1).
    #[test]
    fn get_size_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_get_size
        );
        fakes::boundary_mapped(
            typed,
            9,
            &|c, seed| result_fixture(c, seed, 0x003d_ecf8, EA_FILE_QUEUE_GET_SIZE),
            map,
            &[],
        );
    }

    // -- EAFile_ExistsDefault, the file size workers ------------------------------------------

    #[test]
    fn exists_default_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_exists_default
        );
        fakes::boundary_mapped(
            typed,
            4,
            &|c, seed| {
                let mut r = base_w2(c, seed, 0x3e1700, 0x003e_1700);
                c.bus.write32(OPT_SYNC_PRIORITY, r.next_u32());
                c.g[A0][0] = (FX_MISC + 0x100) as u64;
            },
            map,
            &[],
        );
    }

    /// Branches: the open failing (0) or succeeding (the handle the open stores in the frame is
    /// the one sized and closed, at priority - 1).
    #[test]
    fn get_file_size_worker_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_get_file_size_worker
        );
        fakes::boundary_mapped(
            typed,
            8,
            &|c, seed| {
                let mut r = base_w2(c, seed, 0x3e1728, 0x003e_1728);
                let request = FX_MISC + 0x40;
                c.bus.write32(request, FX_MISC + 0x100);
                c.bus.write32(request + 0xc, r.next_u32());
                fs_script(c, EA_FILE_OPEN, &[seed % 2]);
                side(c, EA_FILE_OPEN, 1, SP - 0x40, FX_MISC + 0x300 + seed);
                c.g[A0][0] = (r.next_u32() % 0x20) as u64;
                c.g[A1][0] = request as u64;
            },
            map,
            &[],
        );
    }

    /// The request in the frame (path, flag 1) and the worker passed to the priority call.
    #[test]
    fn get_file_size_ex_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_get_file_size_ex
        );
        fakes::boundary_mapped(
            typed,
            4,
            &|c, seed| {
                let mut r = base_w2(c, seed, 0x3e1798, 0x003e_1798);
                c.bus.write32(OPT_SYNC_PRIORITY, r.next_u32());
                c.g[A0][0] = (FX_MISC + 0x100) as u64;
            },
            map,
            &[],
        );
    }

    #[test]
    fn get_file_size_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_get_file_size
        );
        fakes::boundary_mapped(
            typed,
            4,
            &|c, seed| {
                let mut r = base_w2(c, seed, 0x3e17d8, 0x003e_17d8);
                c.bus.write32(OPT_SYNC_PRIORITY, r.next_u32());
                c.g[A0][0] = (FX_MISC + 0x100) as u64;
            },
            map,
            &[],
        );
    }

    // -- EAFile_QueueMountBig / OnBigUnmounted / QueueUnmountBig ------------------------------

    /// Branches (seed % 4): no archive mounted, none of that name (the record and header
    /// allocated, the open queued with its callback), the name equal to the second archive's or
    /// the first's (the operation run on that archive at once, the request returned).
    #[test]
    fn queue_mount_big_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_queue_mount_big
        );
        fakes::boundary_mapped(
            typed,
            12,
            &|c, seed| {
                let mut r = base_w2(c, seed, 0x3ddac0, 0x003d_dac0);
                c.bus.write32(OPT_MALLOC, fakes::FAKE + 0x30);
                c.bus.write32(OPT_FREE, fakes::FAKE + 0x40);
                let scenario = seed % 4;
                bigs(c, if scenario == 0 { 0 } else { 2 });
                script(
                    c,
                    STRNCMP,
                    match scenario {
                        1 => &[1][..],
                        2 => &[1, 0][..],
                        _ => &[0][..],
                    },
                );
                c.g[A0][0] = (FX_MISC + 0x100) as u64;
                c.g[A1][0] = sx(r.next_u32());
                c.g[A2][0] = (r.next_u32() % 0x20) as u64;
                c.g[A3][0] = sx(r.next_u32());
            },
            map,
            &[],
        );
    }

    #[test]
    fn on_big_unmounted_matches() {
        fakes::boundary_mapped(
            adapt_on_big_unmounted,
            4,
            &|c, seed| {
                let mut r = base_w2(c, seed, 0x3ddc00, 0x003d_dc00);
                c.g[A0][0] = sx(r.next_u32());
                c.g[A1][0] = sx(r.next_u32());
                c.g[A2][0] = sx(r.next_u32());
            },
            map,
            &[],
        );
    }

    /// Branches: the archive's file inside another archive (error 7) or not; no open files, an
    /// open file out of this archive (status -2, error 8) or out of another; the list empty, the
    /// archive first (the head unlinked), second (the first linked past it) or not in it (error
    /// 5, the null record read at 0).
    #[test]
    fn queue_unmount_big_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_queue_unmount_big
        );
        fakes::boundary_mapped(
            typed,
            24,
            &|c, seed| {
                let mut r = base_w2(c, seed, 0x3ddc30, 0x003d_dc30);
                c.bus.write32(OPT_MALLOC, fakes::FAKE + 0x30);
                c.bus.write32(OPT_FREE, fakes::FAKE + 0x40);
                let bigoff = seed % 2;
                let table = seed / 2 % 3;
                let list = seed / 6 % 4;
                let handle = FX_MISC + 0x600;
                c.bus.write32(handle + H_BIGOFFSET, bigoff);
                // The nodes: 0 and 1 are the list, 2 the owner of a file opened from this
                // archive, 3 the owner of one opened from another.
                bigs(c, 2);
                let other = FX_MISC + 0x700;
                c.bus
                    .write32(FX_BIGS + BIG_HANDLE, if list == 1 { handle } else { other });
                c.bus.write32(
                    FX_BIGS + 0x40 + BIG_HANDLE,
                    if list == 2 { handle } else { other },
                );
                if list == 0 {
                    c.bus.write32(FS_BIGLIST, 0);
                }
                c.bus.write32(FX_BIGS + 0x80 + BIG_HANDLE, handle);
                c.bus.write32(FX_BIGS + 0xc0 + BIG_HANDLE, other);
                c.bus.write32(FS_HANDLES, FX_HANDLES);
                c.bus.write32(FS_MAXOPEN, if table == 0 { 0 } else { 3 });
                for k in 0..3 {
                    c.bus.write32(FX_HANDLES + H_SIZE * k + H_BIGOFFSET, 0);
                }
                c.bus.write32(FX_HANDLES + H_SIZE + H_BIGOFFSET, 1);
                c.bus.write32(
                    FX_HANDLES + H_SIZE + H_INFO,
                    if table == 1 {
                        FX_BIGS + 0x80
                    } else {
                        FX_BIGS + 0xc0
                    },
                );
                c.g[A0][0] = handle as u64;
                c.g[A1][0] = (r.next_u32() % 0x20) as u64;
                c.g[A2][0] = sx(r.next_u32());
            },
            map,
            &[],
        );
    }

    // =========================================================================================
    // The load helpers, the unpacked-size readers, PlatformInit, ResolvePath, PlatformWrite
    // (`target/gate/native/n3/list-n3-w3-eafile.txt`). Same fakes as the lists above
    // ([`base_w2`]) plus the file calls, the sce calls and the RefPack calls these make.
    //
    // The old bodies leave the registers a callee does not take as they were, so the fixtures
    // compare through [`lmap`], which clears the argument registers beyond a callee's arity on
    // both sides (a2/a3 of `EAFile_LoadFile`, a3 of `sceLseek`, ...). The allocator the settings
    // hold is `FAKE + 0x30`, the free function `FAKE + 0x40`; [`alloc_script`] gives the
    // allocator's results (through the map: it is not a hooked function).
    // =========================================================================================

    const ALLOC_FN: u32 = fakes::FAKE + 0x30;
    const FREE_FN: u32 = fakes::FAKE + 0x40;
    const ALLOC_SCRIPT: u32 = GATE + 0x3000;
    /// Nonzero pointers the fixtures' allocator hands out (never dereferenced).
    const BUF_A: u32 = 0x00a0_0000;
    const BUF_B: u32 = 0x00b0_0000;
    const PATH: u32 = FX_MISC + 0x100;
    const REQ: u32 = FX_MISC + 0x40;

    macro_rules! hook_w3 {
        ($(($addr:literal, $slot:path)),* $(,)?) => {
            fn hook_w3() {
                $( fakes::hook(ssx3_game_base::ports::named(stringify!($slot)), gated_fs::<$addr>); )*
            }
        };
    }

    hook_w3! {
        (0x003d_ec60, ssx3_ee::s14::OVERRIDE_003DEC60),
        (0x003e_1908, ssx3_ee::s14::OVERRIDE_003E1908),
        (0x003e_1a70, ssx3_ee::s14::OVERRIDE_003E1A70),
        (0x003e_1bb8, ssx3_ee::s14::OVERRIDE_003E1BB8),
        (0x003e_2190, ssx3_ee::s14::OVERRIDE_003E2190),
        (0x003e_2310, ssx3_ee::s14::OVERRIDE_003E2310),
        (0x003b_4740, ssx3_ee::s13::OVERRIDE_003B4740),
        (0x003b_4818, ssx3_ee::s13::OVERRIDE_003B4818),
        (0x0042_8168, ssx3_ee::s15::OVERRIDE_00428168),
        (0x0042_8600, ssx3_ee::s15::OVERRIDE_00428600),
        // `strcat` too: a fixture's side effect writes the joined path.
        (0x0041_62d0, ssx3_ee::s15::OVERRIDE_004162D0),
    }

    /// [`base_w2`] with this list's extra fakes open, the allocator and free function set and
    /// no allocator script.
    fn base_w3(c: &mut Cpu, seed: u32, salt: u64, entry: u32) -> Rng {
        let r = base_w2(c, seed, salt, entry);
        hook_w3();
        c.bus.write32(OPT_MALLOC, ALLOC_FN);
        c.bus.write32(OPT_FREE, FREE_FN);
        c.bus.write32(ALLOC_SCRIPT, 0);
        c.bus.write32(ALLOC_SCRIPT + 4, 0);
        r
    }

    /// The allocator's results `vals` (cycled).
    fn alloc_script(c: &mut Cpu, vals: &[u32]) {
        c.bus.write32(ALLOC_SCRIPT, vals.len() as u32);
        c.bus.write32(ALLOC_SCRIPT + 4, 0);
        for (i, v) in vals.iter().enumerate() {
            c.bus.write32(ALLOC_SCRIPT + 8 + 4 * i as u32, *v);
        }
    }

    /// The boundary map of this list: the argument registers a callee does not take cleared,
    /// the allocator's scripted results, else [`map`].
    fn lmap(c: &mut Cpu, r: &[u64; 7]) -> Map {
        let t = r[0] as u32;
        let arity = match t {
            EA_FILE_COMPLETE_REQUEST
            | STRLEN
            | BIG_FILE_GET_TYPE
            | BIG_FILE_GET_HEADER_SIZE
            | EAC_GET_UNPACKED_SIZE
            | FREE_FN => 1,
            EA_FILE_GET_SIZE
            | EA_FILE_CLOSE
            | EA_FILE_LOAD_FILE
            | STRCHR
            | STRCAT
            | REFPACK_UNPACK
            | EA_FILE_LOAD_DECOMPRESSED => 2,
            SCE_LSEEK
            | SCE_WRITE
            | EA_TIMER_ADD_CALLBACK
            | EA_MEM_COPY
            | STRNCMP
            | ALLOC_FN
            | EA_FILE_LOAD_FILE_GET_SIZE
            | EA_FILE_LOAD_FILE_INTO
            | EA_FILE_LOAD_DECOMPRESSED_INTO => 3,
            _ => 4,
        };
        let mut rec = *r;
        for reg in rec.iter_mut().take(5).skip(arity + 1) {
            *reg = 0;
        }
        if t == ALLOC_FN {
            let n = c.bus.read32(ALLOC_SCRIPT);
            if n != 0 {
                let i = c.bus.read32(ALLOC_SCRIPT + 4);
                c.bus.write32(ALLOC_SCRIPT + 4, i.wrapping_add(1));
                let v = c.bus.read32(ALLOC_SCRIPT + 8 + 4 * (i % n));
                return Map::AsWith(rec, v as u64);
            }
        }
        if rec != *r {
            return Map::As(rec);
        }
        map(c, r)
    }

    // -- EAFile_LoadFileWorker / LoadFileGetSizeWorker ---------------------------------------

    /// Branches (seed % 3): the open failing (0, nothing else called), the allocation failing
    /// (the file closed, 0), all succeeding (read, close, the buffer). The handle the open
    /// stores in the frame is the one sized, read and closed (at priority - 1).
    #[test]
    fn load_file_worker_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_load_file_worker
        );
        fakes::boundary_mapped(
            typed,
            6,
            &|c, seed| {
                let mut r = base_w3(c, seed, 0x3e1810, 0x003e_1810);
                let scenario = seed % 3;
                c.bus.write32(REQ, PATH);
                c.bus.write32(REQ + LREQ_ARG, r.next_u32());
                fs_script(c, EA_FILE_OPEN, &[(scenario != 0) as u32]);
                side(c, EA_FILE_OPEN, 1, SP - 0x50, FX_MISC + 0x300 + seed);
                if scenario == 1 {
                    alloc_script(c, &[0]);
                }
                c.g[A0][0] = (r.next_u32() % 0x20) as u64;
                c.g[A1][0] = REQ as u64;
            },
            lmap,
            &[],
        );
    }

    /// The same three branches; the size is also stored in the request (+8) on success.
    #[test]
    fn load_file_get_size_worker_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_load_file_get_size_worker
        );
        fakes::boundary_mapped(
            typed,
            6,
            &|c, seed| {
                let mut r = base_w3(c, seed, 0x3e1948, 0x003e_1948);
                let scenario = seed % 3;
                c.bus.write32(REQ, PATH);
                c.bus.write32(REQ + LREQ_ARG, r.next_u32());
                c.bus.write32(REQ + LREQ_SIZE, 0x1234_5678);
                fs_script(c, EA_FILE_OPEN, &[(scenario != 0) as u32]);
                side(c, EA_FILE_OPEN, 1, SP - 0x60, FX_MISC + 0x300 + seed);
                if scenario == 1 {
                    alloc_script(c, &[0]);
                }
                c.g[A0][0] = (r.next_u32() % 0x20) as u64;
                c.g[A1][0] = REQ as u64;
            },
            lmap,
            &[],
        );
    }

    // -- the priority-call wrappers ------------------------------------------------------------

    /// The request in the frame (path, tag, flag) and the worker passed to the priority call,
    /// which comes back or not.
    #[test]
    fn load_file_ex_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_load_file_ex
        );
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = base_w3(c, seed, 0x3e18c8, 0x003e_18c8);
            c.bus.write32(OPT_SYNC_PRIORITY, r.next_u32());
            c.g[A0][0] = PATH as u64;
            c.g[A1][0] = sx(r.next_u32());
        };
        fakes::boundary_mapped(typed, 4, &setup, lmap, &[]);
        fakes::boundary_mapped_every_stop(typed, 1, &setup, lmap, &[]);
    }

    #[test]
    fn load_file_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_load_file
        );
        fakes::boundary_mapped(
            typed,
            4,
            &|c, seed| {
                let mut r = base_w3(c, seed, 0x3e1908, 0x003e_1908);
                c.bus.write32(OPT_SYNC_PRIORITY, r.next_u32());
                c.g[A0][0] = PATH as u64;
                c.g[A1][0] = sx(r.next_u32());
            },
            lmap,
            &[],
        );
    }

    /// Branches (seed % 2): a null `size_out` (nothing stored) or not (the frame's +8 word, which
    /// the priority call's fake writes, stored there).
    fn size_fixture(c: &mut Cpu, seed: u32, salt: u64, entry: u32) {
        let mut r = base_w3(c, seed, salt, entry);
        c.bus.write32(OPT_SYNC_PRIORITY, r.next_u32());
        side(
            c,
            EA_FILE_CALL_WITH_PRIORITY,
            1,
            SP - 0x40 + LREQ_SIZE,
            r.next_u32(),
        );
        c.g[A0][0] = PATH as u64;
        c.g[A1][0] = if seed % 2 == 0 {
            0
        } else {
            (FX_MISC + 0x200) as u64
        };
        c.g[A2][0] = sx(r.next_u32());
    }

    #[test]
    fn load_file_get_size_ex_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_load_file_get_size_ex
        );
        fakes::boundary_mapped(
            typed,
            4,
            &|c, seed| size_fixture(c, seed, 0x3e1a10, 0x003e_1a10),
            lmap,
            &[],
        );
    }

    #[test]
    fn load_file_get_size_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_load_file_get_size
        );
        fakes::boundary_mapped(
            typed,
            4,
            &|c, seed| size_fixture(c, seed, 0x3e1a70, 0x003e_1a70),
            lmap,
            &[],
        );
    }

    /// The value form against the pointer form: the same request, buffer and size.
    #[test]
    fn load_file_get_size_value_matches_pointer() {
        const OUT: u32 = FX_MISC + 0x200;
        fn owned(c: &mut Cpu) {
            let (path, tag) = (arg(c, 0), arg(c, 2));
            let file = ea_file_load_file_get_size_value(c, path, tag).unwrap();
            c.bus.write32(OUT, file.size);
            c.bus.write32(RESULT, file.buffer as u32);
        }
        fakes::boundary_mapped(
            owned,
            8,
            &|c, seed| {
                fakes::may_not_return();
                size_fixture(c, seed, 0x3e1a71, 0x003e_1a70)
            },
            lmap,
            &[],
        );
    }

    // -- EAFile_LoadFileIntoWorker / Ex / Into --------------------------------------------------

    /// Branches: the open failing; the byte limit (request +8) zero, negative (both: no limit,
    /// 0x7fffffff) or positive (that many bytes).
    #[test]
    fn load_file_into_worker_matches() {
        const LIMITS: [u32; 4] = [0, 0xffff_ff00, 0x100, 0x7fff_0000];
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_load_file_into_worker
        );
        fakes::boundary_mapped(
            typed,
            8,
            &|c, seed| {
                let mut r = base_w3(c, seed, 0x3e1ad0, 0x003e_1ad0);
                c.bus.write32(REQ, PATH);
                c.bus.write32(REQ + 4, FX_MISC + 0x500);
                c.bus.write32(REQ + 8, LIMITS[(seed / 2 % 4) as usize]);
                fs_script(c, EA_FILE_OPEN, &[seed % 2]);
                side(c, EA_FILE_OPEN, 1, SP - 0x50, FX_MISC + 0x300 + seed);
                c.g[A0][0] = (r.next_u32() % 0x20) as u64;
                c.g[A1][0] = REQ as u64;
            },
            lmap,
            &[],
        );
    }

    #[test]
    fn load_file_into_ex_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_load_file_into_ex
        );
        fakes::boundary_mapped(
            typed,
            4,
            &|c, seed| {
                let mut r = base_w3(c, seed, 0x3e1b68, 0x003e_1b68);
                c.bus.write32(OPT_SYNC_PRIORITY, r.next_u32());
                c.g[A0][0] = PATH as u64;
                c.g[A1][0] = (FX_MISC + 0x500) as u64;
                c.g[A2][0] = sx(r.next_u32());
            },
            lmap,
            &[],
        );
    }

    #[test]
    fn load_file_into_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_load_file_into
        );
        fakes::boundary_mapped(
            typed,
            4,
            &|c, seed| {
                let mut r = base_w3(c, seed, 0x3e1bb8, 0x003e_1bb8);
                c.bus.write32(OPT_SYNC_PRIORITY, r.next_u32());
                c.g[A0][0] = PATH as u64;
                c.g[A1][0] = (FX_MISC + 0x500) as u64;
                c.g[A2][0] = sx(r.next_u32());
            },
            lmap,
            &[],
        );
    }

    // -- EAFile_LoadFilesWorker / Ex / LoadFiles ------------------------------------------------

    const LIST_PATHS: u32 = FX_MISC + 0x200;
    const LIST_RESULTS: u32 = FX_MISC + 0x280;

    /// Branches: the count zero or negative (1 at once, nothing loaded); one, two or three files
    /// with `EAFile_LoadFile` giving buffers (1), a null in the middle (every file still loaded,
    /// 0), a null at the end.
    #[test]
    fn load_files_worker_matches() {
        const SCRIPTS: [&[u32]; 3] = [&[BUF_A, BUF_B], &[BUF_A, 0, BUF_B], &[BUF_A, BUF_B, 0]];
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_load_files_worker
        );
        fakes::boundary_mapped(
            typed,
            18,
            &|c, seed| {
                let mut r = base_w3(c, seed, 0x3e1c00, 0x003e_1c00);
                let count = [0u32, 0xffff_fffe, 1, 2, 3, 3][(seed % 6) as usize];
                c.bus.write32(REQ, count);
                c.bus.write32(REQ + 4, LIST_PATHS);
                c.bus.write32(REQ + 8, LIST_RESULTS);
                c.bus.write32(REQ + 0xc, r.next_u32());
                for i in 0..3 {
                    c.bus.write32(LIST_PATHS + 4 * i, PATH + 0x20 * i);
                    c.bus.write32(LIST_RESULTS + 4 * i, 0x5555_0000 + i);
                }
                fs_script(c, EA_FILE_LOAD_FILE, SCRIPTS[(seed / 6 % 3) as usize]);
                c.g[A0][0] = sx(r.next_u32());
                c.g[A1][0] = REQ as u64;
            },
            lmap,
            &[],
        );
    }

    /// Branches (seed % 3): the count zero or negative (0, nothing queued) or positive.
    fn files_fixture(c: &mut Cpu, seed: u32, salt: u64, entry: u32) {
        let mut r = base_w3(c, seed, salt, entry);
        c.bus.write32(OPT_SYNC_PRIORITY, r.next_u32());
        c.g[A0][0] = sx([0u32, 0xffff_fff0, 5][(seed % 3) as usize]);
        c.g[A1][0] = LIST_PATHS as u64;
        c.g[A2][0] = LIST_RESULTS as u64;
        c.g[A3][0] = sx(r.next_u32());
        // The priority call's result: 1 (success) or not.
        fs_script(c, EA_FILE_CALL_WITH_PRIORITY, &[(seed / 3 % 2) as u32]);
    }

    #[test]
    fn load_files_ex_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_load_files_ex
        );
        fakes::boundary_mapped(
            typed,
            6,
            &|c, seed| files_fixture(c, seed, 0x3e1c98, 0x003e_1c98),
            lmap,
            &[],
        );
    }

    #[test]
    fn load_files_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_load_files
        );
        fakes::boundary_mapped(
            typed,
            6,
            &|c, seed| files_fixture(c, seed, 0x3e1d00, 0x003e_1d00),
            lmap,
            &[],
        );
    }

    // -- EAFile_LoadBigHeaderWorker / Ex / LoadBigHeader ------------------------------------------

    /// Branches (seed): the open failing; the first allocation failing (the file closed); not a
    /// big file (the buffer freed); a big file with a header of 0x100 bytes, of 2704 (both: the
    /// first buffer is the result) or of 2705 and 0x2000 (a header buffer allocated, the first
    /// copied into it and freed, the rest read); the second allocation failing (the first freed).
    #[test]
    fn load_big_header_worker_matches() {
        // (open, first alloc, is a big file, header size, second alloc)
        const CASES: [(u32, u32, u32, u32, u32); 8] = [
            (0, BUF_A, 1, 0x100, BUF_B),
            (1, 0, 1, 0x100, BUF_B),
            (1, BUF_A, 0, 0x100, BUF_B),
            (1, BUF_A, 1, 0x100, BUF_B),
            (1, BUF_A, 1, 2704, BUF_B),
            (1, BUF_A, 1, 2705, BUF_B),
            (1, BUF_A, 1, 0x2000, BUF_B),
            (1, BUF_A, 1, 0x2000, 0),
        ];
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_load_big_header_worker
        );
        fakes::boundary_mapped(
            typed,
            8,
            &|c, seed| {
                let mut r = base_w3(c, seed, 0x3e1d68, 0x003e_1d68);
                let (open, first, big, header, second) = CASES[seed as usize % 8];
                c.bus.write32(REQ, PATH);
                c.bus.write32(REQ + 8, r.next_u32());
                fs_script(c, EA_FILE_OPEN, &[open]);
                side(c, EA_FILE_OPEN, 1, SP - 0x80, FX_MISC + 0x300 + seed);
                alloc_script(c, &[first, second]);
                fs_script(c, BIG_FILE_GET_TYPE, &[big]);
                fs_script(c, BIG_FILE_GET_HEADER_SIZE, &[header]);
                c.g[A0][0] = (r.next_u32() % 0x20) as u64;
                c.g[A1][0] = REQ as u64;
            },
            lmap,
            &[],
        );
    }

    #[test]
    fn load_big_header_ex_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_load_big_header_ex
        );
        fakes::boundary_mapped(
            typed,
            4,
            &|c, seed| {
                let mut r = base_w3(c, seed, 0x3e1ec8, 0x003e_1ec8);
                c.bus.write32(OPT_SYNC_PRIORITY, r.next_u32());
                c.g[A0][0] = PATH as u64;
                c.g[A1][0] = sx(r.next_u32());
            },
            lmap,
            &[],
        );
    }

    #[test]
    fn load_big_header_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_load_big_header
        );
        fakes::boundary_mapped(
            typed,
            4,
            &|c, seed| {
                let mut r = base_w3(c, seed, 0x3e1f08, 0x003e_1f08);
                c.bus.write32(OPT_SYNC_PRIORITY, r.next_u32());
                c.g[A0][0] = PATH as u64;
                c.g[A1][0] = sx(r.next_u32());
            },
            lmap,
            &[],
        );
    }

    // -- EAFile_GetUnpackedSize / ReadUnpackedSize ----------------------------------------------

    /// Branches (seed % 2): the load into the scratch buffer failing (0, the size not read) or
    /// succeeding (the size read from the buffer in the frame).
    #[test]
    fn get_unpacked_size_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_get_unpacked_size
        );
        fakes::boundary_mapped(
            typed,
            4,
            &|c, seed| {
                base_w3(c, seed, 0x3e2130, 0x003e_2130);
                fs_script(c, EA_FILE_LOAD_FILE_INTO, &[seed % 2]);
                c.g[A0][0] = PATH as u64;
            },
            lmap,
            &[],
        );
    }

    #[test]
    fn read_unpacked_size_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_read_unpacked_size
        );
        fakes::boundary_mapped(
            typed,
            4,
            &|c, seed| {
                base_w3(c, seed, 0x3e2168, 0x003e_2168);
                fs_script(c, EA_FILE_LOAD_FILE_INTO, &[seed % 2]);
                c.g[A0][0] = PATH as u64;
            },
            lmap,
            &[],
        );
    }

    // -- EAFile_LoadDecompressed / LoadDecompressedInto and their thunks --------------------------

    /// Branches (the table): the load failing (0); a size read of 0 or an unpacked size of 0 (the
    /// loaded buffer returned as it is); the copy's allocation failing (the loaded buffer freed,
    /// 0); the unpacked buffer's allocation failing (0); the unpack failing (0); all succeeding.
    #[test]
    fn load_decompressed_matches() {
        // (loaded buffer, size read, unpacked size, allocations, RefPack result)
        type Case = (u32, u32, u32, &'static [u32], u32);
        const CASES: [Case; 7] = [
            (0, 0x200, 0x400, &[BUF_A, BUF_B], 1),
            (BUF_A, 0, 0x400, &[BUF_A, BUF_B], 1),
            (BUF_A, 0x200, 0, &[BUF_A, BUF_B], 1),
            (BUF_A, 0x200, 0x400, &[0], 1),
            (BUF_A, 0x200, 0x400, &[BUF_A, 0], 1),
            (BUF_A, 0x200, 0x400, &[BUF_A, BUF_B], 0),
            (BUF_A, 0x200, 0x400, &[BUF_A, BUF_B], 1),
        ];
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_load_decompressed
        );
        fakes::boundary_mapped(
            typed,
            7,
            &|c, seed| {
                let mut r = base_w3(c, seed, 0x3e2190, 0x003e_2190);
                let (loaded, size, unpacked, allocs, refpack) = CASES[seed as usize % 7];
                fs_script(c, EA_FILE_LOAD_FILE_GET_SIZE, &[loaded]);
                side(c, EA_FILE_LOAD_FILE_GET_SIZE, 1, SP - 0x90, size);
                fs_script(c, EAC_GET_UNPACKED_SIZE, &[unpacked]);
                fs_script(c, REFPACK_UNPACK, &[refpack]);
                alloc_script(c, allocs);
                c.g[A0][0] = PATH as u64;
                c.g[A1][0] = sx(r.next_u32());
            },
            lmap,
            &[],
        );
    }

    /// Branches (the table): the load failing; a size read that is 0 or negative, or an unpacked
    /// size that is 0 or negative (the loaded buffer copied as it is); the allocation failing;
    /// the unpack failing; unpacked data copied with no limit, a limit below and a limit above
    /// the size; the loaded data copied with a limit below its size.
    #[test]
    fn load_decompressed_into_matches() {
        // (loaded buffer, size read, unpacked size, allocations, RefPack result, limit)
        type Case = (u32, u32, u32, &'static [u32], u32, u32);
        const CASES: [Case; 12] = [
            (0, 0x200, 0x400, &[BUF_B], 1, 0),
            (BUF_A, 0, 0x400, &[BUF_B], 1, 0),
            (BUF_A, 0xffff_ff00, 0x400, &[BUF_B], 1, 0),
            (BUF_A, 0x200, 0, &[BUF_B], 1, 0x80),
            (BUF_A, 0x200, 0xffff_fff0, &[BUF_B], 1, 0x1000),
            (BUF_A, 0x200, 0x400, &[0], 1, 0),
            (BUF_A, 0x200, 0x400, &[BUF_B], 0, 0),
            (BUF_A, 0x200, 0x400, &[BUF_B], 1, 0),
            (BUF_A, 0x200, 0x400, &[BUF_B], 1, 0x100),
            (BUF_A, 0x200, 0x400, &[BUF_B], 1, 0x1000),
            (BUF_A, 0x200, 0x400, &[BUF_B], 1, 0xffff_ff00),
            (BUF_A, 0x200, 0x400, &[BUF_B], 1, 0x400),
        ];
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_load_decompressed_into
        );
        fakes::boundary_mapped(
            typed,
            12,
            &|c, seed| {
                base_w3(c, seed, 0x3e2310, 0x003e_2310);
                let (loaded, size, unpacked, allocs, refpack, max) = CASES[seed as usize % 12];
                fs_script(c, EA_FILE_LOAD_FILE_GET_SIZE, &[loaded]);
                side(c, EA_FILE_LOAD_FILE_GET_SIZE, 1, SP - 0x90, size);
                fs_script(c, EAC_GET_UNPACKED_SIZE, &[unpacked]);
                fs_script(c, REFPACK_UNPACK, &[refpack]);
                alloc_script(c, allocs);
                c.g[A0][0] = PATH as u64;
                c.g[A1][0] = (FX_MISC + 0x600) as u64;
                c.g[A2][0] = sx(max);
            },
            lmap,
            &[],
        );
    }

    /// The forwarding wrappers: the arguments reach `EAFile_LoadDecompressed` (path, tag) and
    /// `EAFile_LoadDecompressedInto` (path, destination, limit).
    #[test]
    fn load_decompressed_thunk_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_load_decompressed_thunk
        );
        fakes::boundary_mapped(
            typed,
            4,
            &|c, seed| {
                let mut r = base_w3(c, seed, 0x3e22f0, 0x003e_22f0);
                c.g[A0][0] = PATH as u64;
                c.g[A1][0] = sx(r.next_u32());
            },
            lmap,
            &[],
        );
    }

    #[test]
    fn load_decompressed_into_thunk_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_load_decompressed_into_thunk
        );
        fakes::boundary_mapped(
            typed,
            4,
            &|c, seed| {
                let mut r = base_w3(c, seed, 0x3e2470, 0x003e_2470);
                c.g[A0][0] = PATH as u64;
                c.g[A1][0] = sx(r.next_u32());
                c.g[A2][0] = sx(r.next_u32());
            },
            lmap,
            &[],
        );
    }

    // -- EAFile_PlatformInit ----------------------------------------------------------------------

    /// Branches (seed % 2): the host only (flags | 2, host in use) or the disc as well (flags |
    /// 3, disc in use); the flags the callback registration leaves are what the old body re-reads.
    #[test]
    fn platform_init_matches() {
        fakes::boundary_mapped(
            adapt_platform_init,
            4,
            &|c, seed| {
                let mut r = base_w3(c, seed, 0x3e3020, 0x003e_3020);
                c.bus.write32(SET_AVAILABLE, r.next_u32());
                c.bus.write32(SET_CURRENT, r.next_u32());
                c.g[A0][0] = sx(r.next_u32());
                c.g[A1][0] = (seed % 2) as u64;
            },
            lmap,
            &[],
        );
    }

    // -- EAFile_ResolvePath -----------------------------------------------------------------------

    /// Branches (the table): no prefix on the disc (kind 1: nothing joined but the path) and on
    /// the host (kind 2: the device, the current directory, the path); a path with a leading
    /// separator or tilde (no current directory); the `boot` prefix (3 characters skipped, kind
    /// 1); the host device prefix (its length skipped, kind 2); another prefix with the disc in
    /// use or with no `:` in its second character (returned at once, `kind_out` untouched) or a
    /// drive-letter prefix on the host; a null `kind_out`. The joined path is written by the
    /// last `strcat` (a side effect of the fake) and its backslashes turned into slashes.
    #[test]
    fn resolve_path_matches() {
        // (source, file system in use, strchr, strncmp results, last strcat, kind_out given)
        type Case = (&'static [u8], u32, u32, &'static [u32], u32, bool);
        const CASES: [Case; 11] = [
            (b"dir\\file.txt\0", 1, 0, &[], 2, true),
            (b"dir\\file.txt\0", 2, 0, &[], 3, true),
            (b"\\a\\b\0", 2, 0, &[], 2, true),
            (b"/a/b\0", 1, 0, &[], 1, true),
            (b"~x\0", 2, 0, &[], 2, false),
            (b"cd:\\a\\b.big\0", 2, 1, &[0], 1, true),
            (b"host:\\a\\b\0", 1, 1, &[1, 0], 2, true),
            (b"x:\\a\0", 1, 1, &[1, 1], 0, true),
            (b"xx\\a\0", 2, 1, &[1, 1], 0, true),
            (b"ab:\\a\\b\0", 2, 1, &[1, 1], 3, true),
            (b"ab:\\a\\b\0", 2, 1, &[1, 1], 3, false),
        ];
        fakes::boundary_mapped(
            adapt_resolve_path,
            11,
            &|c, seed| {
                let mut r = base_w3(c, seed, 0x3e3098, 0x003e_3098);
                let (src, current, colon, cmps, nth, kind_out) = CASES[seed as usize % 11];
                put(c, PATH, src);
                put(c, FX_MISC + 0x80, b"host\0");
                put(c, FX_MISC + 0x90, b"cd\0");
                c.bus.write32(SET_DEVICE, FX_MISC + 0x80);
                c.bus.write32(SET_BOOT_PREFIX, FX_MISC + 0x90);
                c.bus.write32(SET_CURRENT, current);
                for i in 0..0x10 {
                    c.bus.write8(FX_MISC + 0x400 + i, 0xee);
                }
                fs_script(c, STRCHR, &[colon * (FX_MISC + 0x108)]);
                script(c, STRLEN, &[4]);
                if !cmps.is_empty() {
                    script(c, STRNCMP, cmps);
                }
                if nth != 0 {
                    // The joined path: two backslashes (turned into slashes).
                    side(c, STRCAT, nth, FX_MISC + 0x400, 0x5c5c);
                }
                c.g[A0][0] = PATH as u64;
                c.g[A1][0] = (FX_MISC + 0x400) as u64;
                c.g[A2][0] = if kind_out {
                    (FX_MISC + 0x200) as u64
                } else {
                    0
                };
                c.bus.write32(FX_MISC + 0x200, r.next_u32());
            },
            lmap,
            &[],
        );
    }

    // -- EAFile_PlatformWrite -----------------------------------------------------------------------

    /// The seek (the file system byte of the descriptor dropped), the write and the completion
    /// with 1; the result is 0.
    #[test]
    fn platform_write_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_platform_write
        );
        fakes::boundary_mapped(
            typed,
            4,
            &|c, seed| {
                let mut r = base_w3(c, seed, 0x3e3478, 0x003e_3478);
                c.g[A0][0] = sx(r.next_u32());
                c.g[A1][0] = (FX_MISC + 0x500) as u64;
                c.g[A2][0] = sx(r.next_u32());
                c.g[A3][0] = sx(r.next_u32() % 0x1000);
            },
            lmap,
            &[],
        );
    }

    // =========================================================================================
    // The CD directory table, the host file service and the small platform functions
    // (`target/gate/native/n3/list-n3-w4-eafile.txt`). [`base_w4`] is [`base_w3`] with the
    // callees these functions make opened (the host file calls, libc, the path and table
    // functions); scripts and side effects are the request layer's ([`fs_script`], [`side`]).
    // =========================================================================================

    macro_rules! hook_w4 {
        ($(($addr:literal, $slot:path)),* $(,)?) => {
            fn hook_w4() {
                $( fakes::hook(ssx3_game_base::ports::named(stringify!($slot)), gated_fs::<$addr>); )*
            }
        };
    }

    hook_w4! {
        (0x0042_7d60, ssx3_ee::s15::OVERRIDE_00427D60),
        (0x0042_7fe8, ssx3_ee::s15::OVERRIDE_00427FE8),
        (0x0042_83a0, ssx3_ee::s15::OVERRIDE_004283A0),
        (0x0041_605c, ssx3_ee::s15::OVERRIDE_0041605C),
        (0x0041_8ef8, ssx3_ee::s15::OVERRIDE_00418EF8),
        (0x0041_87e8, ssx3_ee::s15::OVERRIDE_004187E8),
        (0x003e_36f8, ssx3_ee::s14::OVERRIDE_003E36F8),
        (0x003e_4508, ssx3_ee::s14::OVERRIDE_003E4508),
        (0x003e_48d8, ssx3_ee::s14::OVERRIDE_003E48D8),
        (0x003e_44b0, ssx3_ee::s14::OVERRIDE_003E44B0),
        (0x003e_3d78, ssx3_ee::s14::OVERRIDE_003E3D78),
        (0x003d_e4d0, ssx3_ee::s14::OVERRIDE_003DE4D0),
        (0x003e_3098, ssx3_ee::s14::OVERRIDE_003E3098),
        (0x0031_7fc0, ssx3_ee::s10::OVERRIDE_00317FC0),
        // `EA_MemCopy` too: a fixture's side effect writes the copied name.
        (0x003e_6574, ssx3_ee::s14::OVERRIDE_003E6574),
    }

    /// [`base_w3`] with this list's extra fakes open.
    fn base_w4(c: &mut Cpu, seed: u32, salt: u64, entry: u32) -> Rng {
        let r = base_w3(c, seed, salt, entry);
        hook_w4();
        r
    }

    // -- EAFile_PlatformGetLsn ----------------------------------------------------------------

    /// Branches (seed): device 1 with the entry's sector written through the stack word by the
    /// callee, device 1 with the word left alone (the garbage in it is the result), devices 2,
    /// 0 and 3 (the word cleared, result 0), device -1.
    #[test]
    fn platform_get_lsn_matches() {
        const HANDLES: [u32; 6] = [
            0x0100_0005,
            0x0100_0abc,
            0x0200_0007,
            0x0000_0009,
            0x0300_0001,
            0xff00_0001,
        ];
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_platform_get_lsn
        );
        fakes::boundary_mapped(
            typed,
            6,
            &|c, seed| {
                let mut r = base_w4(c, seed, 0x3e3538, 0x003e_3538);
                c.bus.write32(SP - 0x20, r.next_u32());
                if seed == 0 {
                    side(c, EA_FILE_CD_GET_ENTRY, 1, SP - 0x20, 0x1234_5678);
                }
                c.g[A0][0] = sx(HANDLES[seed as usize]);
            },
            lmap,
            &[],
        );
    }

    // -- EAFile_DelayTicks --------------------------------------------------------------------

    /// The clock advances by `ticks & 0xffff` scanlines and the function returns; an event that
    /// falls due on the way is delivered once, the clock then goes on to the end. (Typed only:
    /// the old body made a semaphore and an alarm.)
    #[test]
    fn delay_ticks_advances_the_clock() {
        use crate::waits::testing::LINE;
        use std::sync::atomic::{AtomicU32, Ordering};
        static EVENTS: AtomicU32 = AtomicU32::new(0);
        fn count_event(c: &mut Cpu) -> bool {
            EVENTS.fetch_add(1, Ordering::SeqCst);
            c.next_event = u64::MAX;
            false
        }
        for (ticks, expect) in [(0u32, 0u64), (3, 3), (0x1_0005, 5), (0xffff, 0xffff)] {
            let mut c = crate::difftest::fresh();
            c.next_event = u64::MAX;
            c.cycles = 1000;
            c.g[A0][0] = ticks as u64;
            c.g[RA][0] = 0x1234;
            adapt_delay_ticks(&mut c);
            assert_eq!(c.cycles, 1000 + expect * LINE, "ticks {ticks:#x}");
            assert_eq!(c.pc, 0x1234);
        }
        let mut c = crate::difftest::fresh();
        c.hooks.event = count_event;
        c.cycles = 1000;
        c.next_event = 1000 + LINE + 7;
        c.g[A0][0] = 3;
        c.g[RA][0] = 0x1234;
        EVENTS.store(0, Ordering::SeqCst);
        adapt_delay_ticks(&mut c);
        assert_eq!(EVENTS.load(Ordering::SeqCst), 1);
        assert_eq!(c.cycles, 1000 + 3 * LINE);
    }

    // -- EAFile_HashName ----------------------------------------------------------------------

    /// Names of 0 (the loop's first round reads the byte before the name), 1, 2, 3, 5, 7, 9 and
    /// 16 characters, random bytes (high ones: signed) around and in them, random seeds.
    #[test]
    fn hash_name_matches() {
        const LENS: [u32; 8] = [0, 1, 2, 5, 9, 16, 3, 7];
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_hash_name
        );
        fakes::boundary_mapped(
            typed,
            8,
            &|c, seed| {
                let mut r = base_w4(c, seed, 0x3e36f8, 0x003e_36f8);
                for i in 0..0x20 {
                    c.bus.write8(PATH - 0x10 + i, r.next_u32() as u8);
                }
                script(c, STRLEN, &[LENS[seed as usize]]);
                c.g[A0][0] = PATH as u64;
                c.g[A1][0] = sx(r.next_u32());
            },
            lmap,
            &[],
        );
    }

    // -- EAFile_CdBuildHashTable --------------------------------------------------------------

    /// Branches (seed): name length setting 0x20 (the names copied), 0 and negative (not);
    /// counts 0, 1, 3 and negative (no entry hashed, the sort still runs); no collision, one
    /// (a second round with the new seed) and two (a third).
    #[test]
    fn cd_build_hash_table_matches() {
        const NAMELENS: [u32; 3] = [0x20, 0, 0xffff_fff0];
        const COUNTS: [u32; 4] = [0, 1, 3, 0xffff_ffff];
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_cd_build_hash_table
        );
        fakes::boundary_mapped(
            typed,
            36,
            &|c, seed| {
                let mut r = base_w4(c, seed, 0x3e39a8, 0x003e_39a8);
                let collide = seed / 12 % 3;
                c.bus.write32(SET_NAMELEN, NAMELENS[(seed % 3) as usize]);
                for k in 0..3 {
                    let e = FX_REQS + 0x108 * k;
                    c.bus.write32(e + 0x100, r.next_u32());
                    c.bus.write32(e + 0x104, r.next_u32());
                }
                if collide >= 1 {
                    side(c, QSORT, 1, HASH_COLLISIONS, 3);
                }
                if collide >= 2 {
                    side2(c, QSORT, 2, HASH_COLLISIONS, 5);
                }
                c.g[A0][0] = FX_REQS as u64;
                c.g[A1][0] = FX_HEADERS as u64;
                c.g[A2][0] = sx(COUNTS[(seed / 3 % 4) as usize]);
                c.g[A3][0] = sx(r.next_u32());
            },
            lmap,
            &[],
        );
    }

    // -- EAFile_CdRemount ---------------------------------------------------------------------

    /// Flags with both bits 1 and 2 (6, 7, 15: bits cleared, the disc mounted) and without (2, 0).
    #[test]
    fn cd_remount_matches() {
        const FLAGS: [u32; 5] = [6, 7, 2, 0xf, 0];
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_cd_remount
        );
        fakes::boundary_mapped(
            typed,
            5,
            &|c, seed| {
                base_w4(c, seed, 0x3e4000, 0x003e_4000);
                c.bus.write32(CD_FLAGS, FLAGS[seed as usize]);
            },
            lmap,
            &[],
        );
    }

    // -- EAFile_CdLookup ----------------------------------------------------------------------

    /// The fixture (seed): six names (a leading `/`, backslashes, lower case, a high byte whose
    /// ctype entry sits below the table, the empty name, `/` alone, one letter) and four search
    /// results (absent, the first, the third, the sixth entry).
    fn lookup_setup(c: &mut Cpu, seed: u32) {
        const NAMES: [&[u8]; 6] = [
            b"/ab\\Cd.x\0",
            b"data\\Mix.pak\0",
            b"\xe9x\\y\0",
            b"\0",
            b"/\0",
            b"A\0",
        ];
        let mut r = base_w4(c, seed, 0x3e4508, 0x003e_4508);
        put(c, PATH, NAMES[(seed % 6) as usize]);
        for ch in b'a'..=b'z' {
            c.bus.write8(CTYPE_TABLE + ch as u32, 2);
        }
        c.bus.write8(CTYPE_TABLE.wrapping_sub(0x17), 2);
        c.bus.write32(CD_SORTED, r.next_u32());
        c.bus.write32(CD_FILES, FX_REQS);
        c.bus.write32(CD_COUNT, 8);
        c.bus.write32(SET_NAMELEN, 0x20);
        let found = match seed / 6 % 4 {
            0 => 0,
            1 => FX_REQS,
            2 => FX_REQS + 2 * 0x2c,
            _ => FX_REQS + 5 * 0x2c,
        };
        fs_script(c, BSEARCH, &[found]);
        c.bus.write32(FX_MISC + 0x300, r.next_u32());
        c.g[A0][0] = PATH as u64;
        c.g[A1][0] = sx(r.next_u32());
        c.g[A2][0] = (FX_MISC + 0x300) as u64;
    }

    /// The normalised bytes and hash, search and index, including live table changes, a
    /// wrapped-zero stride and whole-register null checks. Output may alias the input/settings.
    #[test]
    fn cd_lookup_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_cd_lookup
        );
        fakes::boundary_mapped(
            typed,
            42,
            &|c, seed| {
                lookup_result_fixture(c, seed, 0x003e_4508);
                c.g[A2][0] = match seed % 6 {
                    1 => PATH,
                    2 => SET_NAMELEN,
                    3 => CD_FILES,
                    4 => 0,
                    _ => FX_MISC + 0x300,
                } as u64;
                if seed % 6 == 4 {
                    c.bus.write32(0, 0xfeed_face);
                }
            },
            result_map,
            &[],
        );
    }

    /// The normalised path both sides leave in the frame (the callees are fakes that do not
    /// read it): equal, and for the first name `/AB/CD.X`. In a replay the typed side's path is
    /// its recorded outcome.
    #[test]
    fn cd_lookup_path_matches() {
        fn path(f: fn(&mut Cpu), seed: u32) -> Vec<u8> {
            let mut c = crate::difftest::fresh();
            lookup_setup(&mut c, seed);
            f(&mut c);
            (0..0x100).map(|i| c.bus.read8(SP - 0x160 + i)).collect()
        }
        for seed in 0..6 {
            let typed = path(adapt_cd_lookup, seed);
            {
                use crate::difftest::vectors::{Digest, check_outcome};
                let mut d = Digest::default();
                for w in typed.chunks_exact(8) {
                    d.u64(u64::from_le_bytes(w.try_into().unwrap()));
                }
                check_outcome(seed, &d);
            }
            if seed == 0 {
                assert_eq!(&typed[..9], b"/AB/CD.X\0");
            }
        }
    }

    // -- EAFile_CdGetEntry --------------------------------------------------------------------

    /// Entries 1 to 3; the name, size and sector outputs each given or null (the stride is the
    /// name length setting plus 12).
    #[test]
    fn cd_get_entry_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_cd_get_entry
        );
        fakes::boundary_mapped(
            typed,
            24,
            &|c, seed| {
                let mut r = base_w4(c, seed, 0x3e48d8, 0x003e_48d8);
                c.bus.write32(SET_NAMELEN, 0x20);
                c.bus.write32(CD_FILES, FX_REQS);
                for k in 0..3 {
                    c.bus.write32(FX_REQS + 0x2c * k + 4, r.next_u32());
                    c.bus.write32(FX_REQS + 0x2c * k + 8, r.next_u32());
                }
                c.bus.write32(FX_MISC + 0x300, r.next_u32());
                c.bus.write32(FX_MISC + 0x304, r.next_u32());
                let pick = |on: bool, a: u32| if on { a as u64 } else { 0 };
                c.g[A0][0] = (1 + seed % 3) as u64;
                c.g[A1][0] = pick(seed / 3 % 2 == 0, FX_MISC + 0x340);
                c.g[A2][0] = pick(seed / 6 % 2 == 0, FX_MISC + 0x300);
                c.g[A3][0] = pick(seed / 12 % 2 == 0, FX_MISC + 0x304);
            },
            lmap,
            &[],
        );
    }

    // The four wrappers compose the real generated producer, dropping only its now-internal
    // address call. External calls still use the boundary journal; pointer-output fakes write
    // through the actual supplied pointers, whose stack locations differ without the wrapper.
    const RESULT_GATE: u32 = GATE + 0x4000;
    const RESULT_MAGIC: u32 = 0x6561_0011;
    const RESULT_JOURNAL: u32 = RESULT_GATE + 0x100;

    #[derive(Clone, Copy, Default)]
    struct ResultFixture {
        search: u64,
        open: u64,
        size: u64,
        find_at: u32,
        find_result: u64,
        find_calls: u32,
        handle_out: u32,
        change_handle: bool,
        out: Option<u32>,
        change_out: bool,
        change_table: bool,
        compare_wide: bool,
        compare_calls: u32,
    }

    fn result_text(c: &mut Cpu, at: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        for i in 0..0x100 {
            let byte = c.bus.read8(at.wrapping_add(i));
            bytes.push(byte);
            if byte == 0 {
                return bytes;
            }
        }
        panic!("unterminated result fixture string at {at:#x}");
    }

    fn fake_result_call(c: &mut Cpu, target: u32) {
        let a = [arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3)];
        let fifth = c.g[T0][0];
        let sp = c.g[ssx3_ee_rt::cpu::reg::SP][0] as u32;
        let ra = c.g[RA][0] as u32;
        let fixture = *c.state::<ResultFixture>();
        fakes::fake(c, target, ra);
        let result = match target {
            STRCHR => {
                let bytes = result_text(c, a[0]);
                bytes
                    .iter()
                    .position(|&b| b == a[1] as u8)
                    .map_or(0, |i| a[0].wrapping_add(i as u32)) as u64
            }
            STRCPY => {
                let bytes = result_text(c, a[1]);
                put(c, a[0], &bytes);
                sx(a[0])
            }
            STRNCPY => {
                let bytes = result_text(c, a[1]);
                for i in 0..a[2] {
                    c.bus.write8(
                        a[0].wrapping_add(i),
                        bytes.get(i as usize).copied().unwrap_or(0),
                    );
                }
                sx(a[0])
            }
            STRCMP => {
                let left = result_text(c, a[0]);
                let right = result_text(c, a[1]);
                c.state::<ResultFixture>().compare_calls += 1;
                if fixture.compare_wide && fixture.compare_calls == 0 {
                    0x1_0000_0000
                } else {
                    let mismatch = left
                        .iter()
                        .zip(&right)
                        .find(|(left, right)| left != right)
                        .map_or(0, |(&left, &right)| left as i32 - right as i32);
                    sx(mismatch as u32)
                }
            }
            EA_FILE_HASH_NAME => {
                let bytes = result_text(c, a[0]);
                put(c, RESULT_JOURNAL + 0x100, &bytes);
                let hash = bytes[..bytes.len() - 1].iter().rev().fold(a[1], |h, b| {
                    h.wrapping_mul(33).wrapping_add(*b as i8 as u32)
                });
                sx(hash)
            }
            BSEARCH => {
                let key = c.bus.read32(a[0]);
                c.bus.write32(RESULT_JOURNAL, key);
                c.bus.write64(RESULT_JOURNAL + 8, fifth);
                if fixture.change_table {
                    c.bus.write32(CD_FILES, FX_REQS + 0x100);
                    c.bus.write32(SET_NAMELEN, 0x10);
                }
                fixture.search
            }
            EA_FILE_PLATFORM_OPEN => {
                let bytes = result_text(c, a[0]);
                put(c, RESULT_JOURNAL + 0x800, &bytes);
                c.state::<ResultFixture>().handle_out = a[2];
                c.bus.write32(a[2], 0x0200_0007);
                fixture.open
            }
            EA_FILE_PLATFORM_GET_SIZE => {
                c.bus.write32(RESULT_JOURNAL + 0x10, a[0]);
                if fixture.change_handle {
                    c.bus.write32(fixture.handle_out, 0x0200_000b);
                }
                fixture.size
            }
            EA_FILE_PLATFORM_CLOSE => {
                c.bus.write32(RESULT_JOURNAL + 0x14, a[0]);
                if let Some(out) = fixture.out {
                    let size = c.bus.read32(out);
                    c.bus.write32(RESULT_JOURNAL + 0x18, size);
                    if fixture.change_out {
                        c.bus.write32(out, 0xcafe_babe);
                    }
                }
                0
            }
            BIG_FILE_FIND_ENTRY => {
                let call = fixture.find_calls + 1;
                c.state::<ResultFixture>().find_calls = call;
                let log = RESULT_JOURNAL + 0x20 + fixture.find_calls * 0x20;
                c.bus.write32(log, a[0]);
                c.bus.write32(log + 4, a[2]);
                c.bus.write32(log + 8, a[3].wrapping_sub(sp));
                c.bus.write32(log + 12, (fifth as u32).wrapping_sub(sp));
                let bytes = result_text(c, a[1]);
                put(
                    c,
                    RESULT_JOURNAL + 0x200 + fixture.find_calls * 0x100,
                    &bytes,
                );
                let found = call == fixture.find_at;
                c.bus.write32(a[3], if found { 0x400 } else { 0 });
                c.bus
                    .write32(fifth as u32, if found { fixture.size as u32 } else { 0 });
                if found { fixture.find_result } else { 0 }
            }
            _ => unreachable!("result fixture callee {target:#x}"),
        };
        c.g[V0][0] = result;
    }

    fn gated_result<const A: u32>(c: &mut Cpu) {
        if c.bus.read32(RESULT_GATE) != RESULT_MAGIC {
            return fakes::fall_back(c);
        }
        match A {
            EA_FILE_CD_LOOKUP => ssx3_game_base::difftest::fakes::deleted_body(c),
            EA_FILE_PARSE_BIG_PATH => ssx3_game_base::difftest::fakes::deleted_body(c),
            _ => fake_result_call(c, A),
        }
    }

    macro_rules! hook_results {
        ($(($addr:literal, $slot:path)),* $(,)?) => {
            fn hook_results() {
                $( fakes::hook(ssx3_game_base::ports::named(stringify!($slot)), gated_result::<$addr>); )*
            }
        };
    }

    hook_results! {
        (0x003e_4508, ssx3_ee::s14::OVERRIDE_003E4508),
        (0x003d_e4d0, ssx3_ee::s14::OVERRIDE_003DE4D0),
        (0x003e_36f8, ssx3_ee::s14::OVERRIDE_003E36F8),
        (0x0041_87e8, ssx3_ee::s15::OVERRIDE_004187E8),
        (0x0041_6404, ssx3_ee::s15::OVERRIDE_00416404),
        (0x0041_66f4, ssx3_ee::s15::OVERRIDE_004166F4),
        (0x0041_6ce0, ssx3_ee::s15::OVERRIDE_00416CE0),
        (0x0041_65a8, ssx3_ee::s15::OVERRIDE_004165A8),
        (0x003e_3208, ssx3_ee::s14::OVERRIDE_003E3208),
        (0x003e_34e8, ssx3_ee::s14::OVERRIDE_003E34E8),
        (0x003e_32f8, ssx3_ee::s14::OVERRIDE_003E32F8),
        (0x003e_2768, ssx3_ee::s14::OVERRIDE_003E2768),
    }

    fn result_map(_c: &mut Cpu, r: &[u64; 7]) -> Map {
        match r[0] as u32 {
            EA_FILE_CD_LOOKUP | EA_FILE_PARSE_BIG_PATH => Map::Drop(0),
            _ => Map::Keep,
        }
    }

    fn base_results(c: &mut Cpu, seed: u32, entry: u32) {
        base_w4(c, seed, entry as u64, entry);
        hook_results();
        c.bus.write32(RESULT_GATE, RESULT_MAGIC);
        *c.state::<ResultFixture>() = ResultFixture::default();
    }

    fn lookup_result_fixture(c: &mut Cpu, seed: u32, entry: u32) {
        lookup_setup(c, seed % 24);
        c.pc = entry;
        hook_results();
        c.bus.write32(RESULT_GATE, RESULT_MAGIC);
        let case = seed / 6 % 7;
        *c.state::<ResultFixture>() = ResultFixture {
            search: match case {
                0 => 0,
                1 => FX_REQS as u64,
                2 => (FX_REQS + 2 * 0x2c) as u64,
                3 => (FX_REQS + 5 * 0x2c) as u64,
                4 => (FX_REQS + 0x100 + 2 * 0x1c) as u64,
                5 => FX_REQS as u64,
                _ => 0x1_0000_0000,
            },
            change_table: case == 4,
            ..ResultFixture::default()
        };
        if case == 5 {
            c.bus.write32(SET_NAMELEN, 0xffff_fff4);
        }
    }

    fn parse_result_fixture(c: &mut Cpu, seed: u32, entry: u32) {
        base_results(c, seed, entry);
        let kind = seed % 4;
        let case = seed / 4 % 8;
        put(
            c,
            PATH,
            match kind {
                0 | 1 => b"plain.dat\0",
                2 => b"|entry.dat\0",
                _ => b"arch|entry.dat\0",
            },
        );
        bigs(c, if case == 0 { 0 } else { 2 });
        put(
            c,
            FX_HANDLES + H_NAME,
            if case == 4 || case == 6 {
                b"arch\0"
            } else {
                b"other\0"
            },
        );
        put(c, FX_HANDLES + H_SIZE + H_NAME, b"arch\0");
        *c.state::<ResultFixture>() = ResultFixture {
            open: match case {
                1 | 7 => 1,
                2 => 0x1_0000_0000,
                _ => 0,
            },
            size: match case {
                2 => 0,
                7 => 0x1234_5678_8000_0007,
                _ => 0x1234,
            },
            find_at: match case {
                3 | 6 => 1,
                4 => 2,
                _ => 0,
            },
            find_result: if case == 6 {
                0x1_0000_0000
            } else {
                FX_HEADERS as u64
            },
            change_handle: case == 7,
            compare_wide: case == 6,
            ..ResultFixture::default()
        };
        c.g[A0][0] = PATH as u64;
        c.g[A1][0] = (kind == 1) as u64;
        c.g[A2][0] = (FX_MISC + 0x300) as u64;
    }

    // -- EAFile_CdFindEntry -------------------------------------------------------------------

    /// Real lookup: absent/first/third/sixth, live table/stride changes, successful index zero
    /// when the stride wraps to zero, and a non-null whole-register result with a zero low word.
    #[test]
    fn cd_find_entry_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_cd_find_entry
        );
        fakes::boundary_mapped(
            typed,
            42,
            &|c, seed| lookup_result_fixture(c, seed, 0x003e_4968),
            result_map,
            &[],
        );
    }

    // -- EAFile_PathExists, GetPathSizeChecked, GetPathSize -----------------------------------

    /// Real parser: plain/any/named paths; absent, empty, platform/archive hits; noncanonical
    /// nonzero returns; a handle changed by the size call, and a sign-extended size result.
    #[test]
    fn path_exists_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_path_exists
        );
        fakes::boundary_mapped(
            typed,
            32,
            &|c, seed| parse_result_fixture(c, seed, 0x0031_7f38),
            result_map,
            &[],
        );
    }

    #[test]
    fn get_path_size_checked_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_get_path_size_checked
        );
        fakes::boundary_mapped(
            typed,
            32,
            &|c, seed| parse_result_fixture(c, seed, 0x0031_7f60),
            result_map,
            &[],
        );
    }

    #[test]
    fn get_path_size_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_get_path_size
        );
        fakes::boundary_mapped(
            typed,
            32,
            &|c, seed| parse_result_fixture(c, seed, 0x0031_7f98),
            result_map,
            &[],
        );
    }

    // -- EAFile_EmptyStub, EAFile_EmptyStub_Wrapper ---------------------------------------------

    #[test]
    fn empty_stub_matches() {
        fakes::boundary_mapped(
            adapt_empty_stub,
            2,
            &|c, seed| {
                base_w4(c, seed, 0x317fc0, 0x0031_7fc0);
            },
            lmap,
            &[],
        );
    }

    /// The stub is called once.
    #[test]
    fn empty_stub_wrapper_matches() {
        fakes::boundary_mapped(
            adapt_empty_stub_wrapper,
            2,
            &|c, seed| {
                base_w4(c, seed, 0x317fc8, 0x0031_7fc8);
            },
            lmap,
            &[],
        );
    }

    // -- EAFile_Write -------------------------------------------------------------------------

    /// The chunked transfer called with the caller's arguments (the priority in `t0`).
    #[test]
    fn write_matches() {
        let (_, typed) = with_v0!(ssx3_game_base::difftest::fakes::deleted_body, adapt_write);
        fakes::boundary_mapped(
            typed,
            4,
            &|c, seed| {
                let mut r = base_w4(c, seed, 0x3dec80, 0x003d_ec80);
                for reg in [A0, A1, A2, A3] {
                    c.g[reg][0] = sx(r.next_u32());
                }
                c.g[T0][0] = sx(r.next_u32() % 8);
            },
            lmap,
            &[],
        );
    }

    // -- EAFile_CdReset -----------------------------------------------------------------------

    /// Branches (seed): the read accepted at once or after two refusals (a delay each); the
    /// sync idle at once or busy first (a delay each round); no error, one error (a second
    /// round) or ten (the drive re-initialised, the retry budget refilled) before success.
    #[test]
    fn cd_reset_matches() {
        const ERRORS: [&[u32]; 3] = [&[0], &[1, 0], &[1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0]];
        const READS: [&[u32]; 2] = [&[1], &[0, 0, 1]];
        const SYNCS: [&[u32]; 2] = [&[0], &[1, 0]];
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_cd_reset
        );
        fakes::boundary_mapped(
            typed,
            12,
            &|c, seed| {
                let mut r = base_w4(c, seed, 0x3e3618, 0x003e_3618);
                script(c, SCE_CD_GET_ERROR, ERRORS[(seed % 3) as usize]);
                script(c, SCE_CD_READ, READS[(seed / 3 % 2) as usize]);
                script(c, SCE_CD_SYNC, SYNCS[(seed / 6 % 2) as usize]);
                c.bus.write32(CD_LBA, r.next_u32() % 0x1000);
                c.bus.write32(SET_MMODE, r.next_u32());
            },
            lmap,
            &[],
        );
    }

    // -- EAFile_CdScanDir ---------------------------------------------------------------------

    /// One sector of records (`.`, `..`, a file with an unaligned record, a directory, a file
    /// whose name ends in a dot before `;1`, a file with a one-letter name, the end): the table
    /// entries added (sector and size words), the directory scanned through the recursive call
    /// with the path and sector saved around it, one to three sectors (the same one is read
    /// again; the dot of `ZZ.` is cleared the first time), a table already holding two entries
    /// or none. The path joins (fake string
    /// functions) are compared as calls.
    #[test]
    fn cd_scan_dir_matches() {
        fn record(c: &mut Cpu, at: u32, len: u8, flags: u8, lba: u32, size: u32, name: &[u8]) {
            c.bus.write8(at, len);
            for i in 0..4 {
                c.bus.write8(at + 2 + i, (lba >> (8 * i)) as u8);
                c.bus.write8(at + 0xa + i, (size >> (8 * i)) as u8);
            }
            c.bus.write8(at + 0x19, flags);
            c.bus.write8(at + 0x20, name.len() as u8);
            put(c, at + 0x21, name);
        }
        let sector = DATA + 0x6000;
        fakes::boundary_mapped(
            adapt_cd_scan_dir,
            6,
            &|c, seed| {
                let mut r = base_w4(c, seed, 0x3e3758, 0x003e_3758);
                put(c, sector, &[0u8; 0x100]);
                record(c, sector, 0x22, 2, 0x10, 0x800, b"\0");
                record(c, sector + 0x22, 0x22, 2, 0x11, 0x800, b"\x01");
                record(
                    c,
                    sector + 0x44,
                    0x28,
                    0,
                    0x1234_5678,
                    0x0001_8000,
                    b"AB.X;1",
                );
                record(c, sector + 0x6c, 0x24, 2, 0x2222, 0x2801, b"SUB");
                record(
                    c,
                    sector + 0x90,
                    0x27,
                    0,
                    0x0300_0001,
                    0x4000_0002,
                    b"ZZ.;1",
                );
                record(c, sector + 0xb7, 0x25, 0, 0x5, 0x6, b"Q;1");
                script(c, EA_FILE_CD_RESET, &[sector]);
                // The fourth copy (the name of `ZZ.;1`, three characters) leaves a dot where the
                // function looks for one (the frame's third byte).
                side(c, EA_MEM_COPY, 4, SP - 0x9c0, 0x002e_0000);
                c.bus.write32(DIR_ENTRIES, FX_REQS);
                c.bus.write32(DIR_COUNT, if seed / 3 == 0 { 0 } else { 2 });
                c.bus.write32(CD_LBA, r.next_u32());
                c.g[A0][0] = sx(r.next_u32());
                c.g[A1][0] = (1 + seed % 3) as u64;
            },
            lmap,
            &[],
        );
    }

    // -- EAFile_CdCompareHash -----------------------------------------------------------------

    /// Less, greater (with the high bit), equal (the collision count rises) and the signed edge.
    #[test]
    fn cd_compare_hash_matches() {
        const PAIRS: [(u32, u32); 6] = [
            (1, 2),
            (0xffff_fff0, 5),
            (5, 0xffff_fff0),
            (7, 7),
            (0, 0),
            (0x8000_0000, 0x7fff_ffff),
        ];
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_cd_compare_hash
        );
        fakes::boundary_mapped(
            typed,
            6,
            &|c, seed| {
                let mut r = base_w4(c, seed, 0x3e3968, 0x003e_3968);
                let (a, b) = PAIRS[seed as usize];
                c.bus.write32(FX_MISC + 0x500, a);
                c.bus.write32(FX_MISC + 0x504, b);
                c.bus.write32(HASH_COLLISIONS, r.next_u32());
                c.g[A0][0] = (FX_MISC + 0x500) as u64;
                c.g[A1][0] = (FX_MISC + 0x504) as u64;
            },
            lmap,
            &[],
        );
    }

    // -- EAFile_Shutdown ----------------------------------------------------------------------

    /// No archive, one and three (header freed, file closed, each); the manager's memory
    /// present (freed through the allocator option, the word cleared) or not.
    #[test]
    fn shutdown_matches() {
        fakes::boundary_mapped(
            adapt_shutdown,
            6,
            &|c, seed| {
                let mut r = base_w4(c, seed, 0x3dcde0, 0x003d_cde0);
                bigs(c, [0, 1, 3][(seed % 3) as usize]);
                for k in 0..3 {
                    c.bus.write32(FX_HANDLES + H_SIZE * k, r.next_u32());
                }
                c.bus
                    .write32(FS_MEM, if seed / 3 == 0 { 0 } else { FX_MISC + 0x600 });
            },
            lmap,
            &[],
        );
    }

    // -- EAFile_HostWriteFile, EAFile_HostWriteFileChecked --------------------------------------

    const WRITE_LENS: [u32; 6] = [0, 0x10, 0x1000, 0x1001, 0x2500, 0xffff_fff0];

    fn host_write_fixture(c: &mut Cpu, seed: u32, entry: u32, checked: bool) {
        const WRITES: [&[u32]; 3] = [&[0], &[0xffff_ffff], &[0, 0xffff_ffff]];
        const CLOSES: [&[u32]; 2] = [&[0], &[0xffff_ffff]];
        let mut r = base_w4(c, seed, entry as u64, entry);
        put(c, PATH, b"dir\\file.bin\0");
        put(c, FX_MISC + 0x80, b"host\0");
        c.bus.write32(SET_DEVICE, FX_MISC + 0x80);
        script(c, STRLEN, &[4]);
        script(c, STRNCMP, &[seed % 2]);
        fs_script(
            c,
            SCE_OPEN,
            &[if seed / 12 % 2 == 0 { 5 } else { 0xffff_ffff }],
        );
        let (wv, cl) = if checked {
            (seed / 24 % 3, seed / 72 % 2)
        } else {
            (0, 0)
        };
        fs_script(c, SCE_WRITE, WRITES[wv as usize]);
        fs_script(c, SCE_CLOSE, CLOSES[cl as usize]);
        c.g[A0][0] = PATH as u64;
        c.g[A1][0] = (FX_HEADERS + 0x10 * (r.next_u32() % 4)) as u64;
        c.g[A2][0] = sx(WRITE_LENS[(seed / 2 % 6) as usize]);
    }

    /// Branches (seed): the path with the device name in front or not (the device copied
    /// first), lengths 0, 0x10, 0x1000 (one block), 0x1001 and 0x2500 (several blocks, the
    /// buffer advancing) and negative; the open refused (0, nothing else called) or not.
    #[test]
    fn host_write_file_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_host_write_file
        );
        fakes::boundary_mapped(
            typed,
            24,
            &|c, seed| host_write_fixture(c, seed, 0x003e_1f48, false),
            lmap,
            &[],
        );
    }

    /// As above, with the first, the second or no write failing (the file left open, 0) and the
    /// close failing or not.
    #[test]
    fn host_write_file_checked_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_host_write_file_checked
        );
        fakes::boundary_mapped(
            typed,
            144,
            &|c, seed| host_write_fixture(c, seed, 0x003e_2030, true),
            lmap,
            &[],
        );
    }

    // -- EAFile_CompleteRequest ---------------------------------------------------------------

    /// Branches (seed bits): no request executing (only the count rises) or one; it cancelled
    /// (-1), failed (-2) or done (1); with a completion handler (called with the request word,
    /// the status and the user data) or without; the count back at zero (the queue serviced) or
    /// not.
    #[test]
    fn complete_request_matches() {
        fakes::boundary_mapped(
            adapt_complete_request,
            32,
            &|c, seed| {
                let mut r = base_w4(c, seed, 0x3de420, 0x003d_e420);
                let req = FX_REQS;
                c.bus.write32(FS_EXEC, if seed & 1 == 0 { 0 } else { req });
                c.bus.write32(req, r.next_u32());
                c.bus.write32(req + OP_CANCELLED, (seed >> 1) & 1);
                c.bus.write32(req + OP_STATUS, r.next_u32());
                c.bus.write32(req + OP_USERDATA, r.next_u32());
                c.bus.write32(
                    req + OP_CALLBACK,
                    if (seed >> 2) & 1 == 0 {
                        0
                    } else {
                        fakes::FAKE + 0x50
                    },
                );
                c.bus
                    .write32(FS_PAUSED, if (seed >> 3) & 1 == 0 { 0 } else { 3 });
                c.g[A0][0] = ((seed >> 4) & 1) as u64;
            },
            lmap,
            &[],
        );
    }

    // -- EAFile_PlatformOpen ------------------------------------------------------------------

    /// Branches (seed): device 1 found (the index tagged) and not found; device 2 with each
    /// of the eight low flag values (1, 0, 2, 6 pick a mode: the open succeeding or refused;
    /// the others store -1) and extra high bits; other devices (0, 3).
    #[test]
    fn platform_open_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_platform_open
        );
        fakes::boundary_mapped(
            typed,
            20,
            &|c, seed| {
                let mut r = base_w4(c, seed, 0x3e3208, 0x003e_3208);
                let (kind, found, flags, refused) = match seed {
                    0 => (1, 1, 5, 0),
                    1 => (1, 0, 5, 0),
                    2..=17 => (2, 0, ((seed - 2) / 2) | 0x30, (seed - 2) % 2),
                    18 => (0, 0, 1, 0),
                    _ => (3, 0, 1, 0),
                };
                put(c, PATH, b"cd:\\a.big\0");
                side(c, EA_FILE_RESOLVE_PATH, 1, SP - 0x140 + 0x100, kind);
                fs_script(c, EA_FILE_CD_LOOKUP, &[found]);
                fs_script(c, SCE_OPEN, &[if refused == 0 { 7 } else { 0xffff_ffff }]);
                c.bus.write32(FX_MISC + 0x300, r.next_u32() & 0xff_ffff);
                c.g[A0][0] = PATH as u64;
                c.g[A1][0] = sx(flags);
                c.g[A2][0] = (FX_MISC + 0x300) as u64;
            },
            lmap,
            &[],
        );
    }

    // -- EAFile_PlatformClose / PlatformGetSize -----------------------------------------------

    /// Device 2 with the read service positioned in that file (the word set to -1) and in
    /// another; devices 1, 0, 3 and -1 (nothing).
    #[test]
    fn platform_close_matches() {
        const HANDLES: [u32; 6] = [
            0x0200_0009,
            0x0200_0009,
            0x0100_0009,
            0x0000_0009,
            0x0300_0009,
            0xff00_0009,
        ];
        const HOST: [u32; 6] = [9, 4, 9, 9, 9, 9];
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_platform_close
        );
        fakes::boundary_mapped(
            typed,
            6,
            &|c, seed| {
                base_w4(c, seed, 0x3e32f8, 0x003e_32f8);
                c.bus.write32(HOST_FD, HOST[seed as usize]);
                c.g[A0][0] = sx(HANDLES[seed as usize]);
            },
            lmap,
            &[],
        );
    }

    /// Device 1 (the table's size), others (the seek to the end).
    #[test]
    fn platform_get_size_matches() {
        const HANDLES: [u32; 4] = [0x0100_0003, 0x0200_0004, 0x0000_0005, 0x0300_0006];
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_platform_get_size
        );
        fakes::boundary_mapped(
            typed,
            4,
            &|c, seed| {
                base_w4(c, seed, 0x3e34e8, 0x003e_34e8);
                c.g[A0][0] = sx(HANDLES[seed as usize]);
            },
            lmap,
            &[],
        );
    }

    // -- EAFile_HostReadService ---------------------------------------------------------------

    /// Branches (seed): nothing pending; another file (seek); the same file at another position
    /// (seek); the same place (no seek); a short read and a failed read (the request completed
    /// with failure).
    #[test]
    fn host_read_service_matches() {
        let (_, typed) = with_v0!(
            ssx3_game_base::difftest::fakes::deleted_body,
            adapt_host_read_service
        );
        fakes::boundary_mapped(
            typed,
            7,
            &|c, seed| {
                base_w4(c, seed, 0x3e33b0, 0x003e_33b0);
                c.bus.write32(HOST_REQ, (seed != 0) as u32);
                c.bus.write32(HOST_REQ + 4, 7);
                c.bus.write32(HOST_REQ + 8, FX_HEADERS);
                c.bus.write32(HOST_REQ + 0xc, 0x1000);
                c.bus.write32(HOST_REQ + 0x10, 0x200);
                c.bus.write32(HOST_FD, if seed == 1 { 3 } else { 7 });
                c.bus
                    .write32(HOST_POS, if seed == 2 { 0x800 } else { 0x1000 });
                let read = match seed {
                    4 => 0x100,
                    5 => 0xffff_ffff,
                    _ => 0x200,
                };
                fs_script(c, SCE_READ, &[read]);
            },
            lmap,
            &[],
        );
    }

    /// An event in the middle of the delay is delivered on time and may leave `pc` elsewhere;
    /// the delay still ends on its scanline.
    #[test]
    fn delay_ticks_delivers_each_event_on_time() {
        use crate::waits::testing::{LINE, MOVED, watch};
        let mut c = crate::difftest::fresh();
        c.pc = 0x1234;
        let w = watch(
            &mut c,
            LINE + 7,
            |_, _| {},
            |c| ea_file_delay_ticks(c, 0x1_0003),
        );
        assert_eq!(w.events, [(LINE + 7, 0x1234), (2 * LINE + 14, MOVED)]);
        assert_eq!(w.end, (3 * LINE, MOVED));
    }
}
