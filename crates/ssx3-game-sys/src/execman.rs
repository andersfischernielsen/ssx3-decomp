//! `PS2ExecMan` (the execution manager, `self`, 0x142c0 bytes) without the kernel: its four
//! semaphores are counters of [`ExecSync`], its two threads are jobs (`Hooks::start_job`) and
//! its VBlank-end handler is routed by `Hooks::add_handler` (`target/gate/native/n1/design.md`).
//!
//! The semaphores (all events, initial count 0):
//! - callback `self+0xc`: [`ps2_exec_man_wait_sema`] takes it, `PS2ExecMan_v14` gives it;
//! - frame `self+0x18`: `v05` gives it while `self+0x1c` (waiting) is set, [`wait_frame`] and
//!   [`frame_wait`] take it and drain it;
//! - job `self+0x14044`: `v09` stores the job at `self+0x14048` and gives it, the worker takes it;
//! - VSync `self+0x4034`: the VBlank-end handler gives it unless `self+0x4038` is set, the VSync
//!   thread takes it.
//!
//! The kernel object ids the old bodies stored (the four semaphores, `gp+0xddc`) are no longer
//! written; the two thread ids at `self+0x4030` / `self+0x14040` (and `gp+0xddc`) now hold what
//! `start_job` answered.
//!
//! Registers appear only in the adapters at the end ([`TYPED`]); every typed function takes and
//! returns Rust values. The thread bodies (`PS2ExecMan_VSyncThread`, `_WorkerThread`,
//! `_WaitFrame`) are the async functions [`vsync_thread`], [`worker_thread`] and [`wait_frame`]
//! for the loop jobs to call; their register adapters halt ("runs as a job").

use crate::abi::{self, ret};
use crate::call::{Flow, gcall, gvcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::exec::{Ctx, JobFn};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};

// -- The object's fields -----------------------------------------------------------------------

/// Slot table (vtable) pointer.
pub const VT: u32 = 0x8;
/// The callback semaphore's id word (not written any more).
pub const CALLBACK_SEMA: u32 = 0xc;
/// The main thread's id.
pub const MAIN_THREAD: u32 = 0x10;
/// The main thread's priority, as `ReferThreadStatus` answered at init.
pub const MAIN_PRIORITY: u32 = 0x14;
/// The frame semaphore's id word (not written any more).
pub const FRAME_SEMA: u32 = 0x18;
/// Set while the main thread waits for the frame semaphore.
pub const WAITING: u32 = 0x1c;
/// Shutdown flag: the threads end when it is set.
pub const SHUTDOWN: u32 = 0x20;
/// Bottom of the VSync thread's stack (0x4000 bytes).
pub const VSYNC_STACK: u32 = 0x30;
/// The VSync thread's id.
pub const VSYNC_THREAD: u32 = 0x4030;
/// The VSync semaphore's id word (not written any more).
pub const VSYNC_SEMA: u32 = 0x4034;
/// Set while a callback runs synchronously: the VBlank handler does not wake the VSync thread.
pub const VSYNC_BUSY: u32 = 0x4038;
/// Bottom of the worker thread's stack (0x10000 bytes).
pub const WORKER_STACK: u32 = 0x4040;
/// The worker thread's id.
pub const WORKER_THREAD: u32 = 0x1_4040;
/// The job semaphore's id word (not written any more).
pub const JOB_SEMA: u32 = 0x1_4044;
/// The pending job (an object with a vtable), 0 when the worker is idle.
pub const JOB: u32 = 0x1_4048;
/// The VU0 context saved at init.
pub const VU0_CONTEXT: u32 = 0x1_4080;
/// The VBlank-end interrupt handler's id.
pub const INTC_ID: u32 = 0x1_4290;

/// Slot-table offsets (`{ i16 delta; i16; u32 fn }`, 8 bytes each) as `gvcall` slot numbers.
const SLOT_CALLBACK: u32 = 0x28 / 8;
const SLOT_PRE_WAIT: u32 = 0x58 / 8;
const SLOT_POST_WAIT: u32 = 0x60 / 8;

/// The main thread's id (`GetThreadId` of every job that reaches this unit).
const MAIN_THREAD_ID: u32 = 1;
/// The main thread's priority (what the kernel's `ReferThreadStatus` answers for it).
const MAIN_THREAD_PRIORITY: u32 = 0;
/// The semaphores' maximum count (`CreateSema`).
const MAX_COUNT: u32 = 0x400;

/// The program's `gp` (the threads' `gp`).
const PROGRAM_GP: u32 = 0x004a_30f0;
const WORKER_ENTRY: u32 = 0x0031_ac60;
const VSYNC_ENTRY: u32 = 0x0031_ac08;
/// `PS2ExecMan_VBlankEndIntc` and the handler it calls (`PS2ExecMan_VBlankSignal`).
const VBLANK_END_INTC: u32 = 0x0031_a490;
const VBLANK_SIGNAL: u32 = 0x0031_abd0;
/// VBlank-end is INTC cause 3.
const INTC_VBLANK_END: u32 = 3;
/// Where `start_job` puts a thread's `sp`: the stack top minus the kernel's initial frame.
const STACK_TOP_GAP: u32 = 0x2a0;

const VU0_SAVE_CONTEXT: u32 = 0x0031_a308;
const VU0_RESTORE_CONTEXT: u32 = 0x0031_a3c0;

/// The four semaphores' counts.
#[derive(Default)]
pub struct ExecSync {
    /// `self+0xc`.
    pub callback: u32,
    /// `self+0x18`.
    pub frame: u32,
    /// `self+0x14044`.
    pub job: u32,
    /// `self+0x4034`.
    pub vsync: u32,
}

type Sema = fn(&mut ExecSync) -> &mut u32;

fn callback(s: &mut ExecSync) -> &mut u32 {
    &mut s.callback
}
fn frame(s: &mut ExecSync) -> &mut u32 {
    &mut s.frame
}
fn job(s: &mut ExecSync) -> &mut u32 {
    &mut s.job
}
fn vsync(s: &mut ExecSync) -> &mut u32 {
    &mut s.vsync
}

/// `SignalSema`/`iSignalSema`: one more count, and the jobs are polled again.
fn give(c: &mut Cpu, sema: Sema) {
    let n = sema(c.state::<ExecSync>());
    *n = (*n + 1).min(MAX_COUNT);
    c.wake();
}

/// `PollSema`: take one count if there is one.
fn take(c: &mut Cpu, sema: Sema) -> bool {
    let n = sema(c.state::<ExecSync>());
    if *n == 0 {
        return false;
    }
    *n -= 1;
    true
}

/// `WaitSema` in a job: poll until there is a count.
async fn wait(cx: &mut Ctx, sema: Sema) {
    while !take(cx.cpu(), sema) {
        cx.yield_now().await;
    }
}

/// Wait for the VSync semaphore (the VBlank handler gives it): the VSync thread's wait.
pub async fn vsync_wait(cx: &mut Ctx, _this: u32) {
    wait(cx, vsync).await
}

/// Wait for the job semaphore (`v09` gives it): the worker's wait.
pub async fn job_wait(cx: &mut Ctx, _this: u32) {
    wait(cx, job).await
}

/// The main thread's wait for the frame semaphore: mark waiting, wait, clear the mark, drain
/// the semaphore.
pub async fn frame_wait(cx: &mut Ctx, this: u32) {
    cx.cpu().sw(this + WAITING, 1);
    wait(cx, frame).await;
    let c = cx.cpu();
    c.sw(this + WAITING, 0);
    c.state::<ExecSync>().frame = 0;
}

// -- Init, shutdown ----------------------------------------------------------------------------

/// `void PS2ExecMan_Init(PS2ExecMan* self)` (0x31a6d8): save the VU0 context into the manager,
/// record the main thread, start the worker and the VSync thread as jobs and route the VBlank-end
/// interrupt (INTC 3) to `PS2ExecMan_VBlankEndIntc` with `PS2ExecMan_VBlankSignal` as its
/// argument.
pub fn ps2_exec_man_init(c: &mut Cpu, this: u32) -> Flow {
    *c.state::<ExecSync>() = ExecSync::default();
    c.sw(this + SHUTDOWN, 0);
    gcall(c, VU0_SAVE_CONTEXT, [this + VU0_CONTEXT])?;
    c.sw(this + MAIN_THREAD, MAIN_THREAD_ID as u64);
    c.sw(this + MAIN_PRIORITY, MAIN_THREAD_PRIORITY as u64);
    c.sw(this + WAITING, 0);
    c.sw(this + JOB, 0);
    let sp = this
        .wrapping_add(WORKER_STACK)
        .wrapping_add(0x1_0000)
        .wrapping_sub(STACK_TOP_GAP);
    let worker = (c.hooks.start_job)(c, WORKER_ENTRY, this, PROGRAM_GP, sp);
    c.sw(this + WORKER_THREAD, worker as u32 as u64);
    let gp = c.g[GP][0] as u32;
    c.sw(gp.wrapping_add(0xddc), worker as u32 as u64);
    c.sw(this + VSYNC_BUSY, 0);
    let sp = this
        .wrapping_add(VSYNC_STACK)
        .wrapping_add(0x4000)
        .wrapping_sub(STACK_TOP_GAP);
    let vsync_thread = (c.hooks.start_job)(c, VSYNC_ENTRY, this, PROGRAM_GP, sp);
    c.sw(this + VSYNC_THREAD, vsync_thread as u32 as u64);
    (c.hooks.irq_enable)(c, false, INTC_VBLANK_END, false);
    let id = (c.hooks.add_handler)(c, false, INTC_VBLANK_END, VBLANK_END_INTC, VBLANK_SIGNAL);
    c.sw(this + INTC_ID, id as u32 as u64);
    (c.hooks.irq_enable)(c, false, INTC_VBLANK_END, true);
    Ok(())
}

/// `void PS2ExecMan_v03(PS2ExecMan* self)` (0x31a920), the shutdown: remove the VBlank-end
/// handler, set the shutdown flag and wake the worker and the VSync thread, which end on it.
/// (The old body then slept until both had exited and deleted the threads and semaphores.)
pub fn ps2_exec_man_v03(c: &mut Cpu, this: u32) {
    (c.hooks.irq_enable)(c, false, INTC_VBLANK_END, false);
    let id = c.lw(this + INTC_ID) as u32 as i32;
    (c.hooks.remove_handler)(c, false, id);
    (c.hooks.irq_enable)(c, false, INTC_VBLANK_END, true);
    c.sw(this + SHUTDOWN, 1);
    give(c, job);
    give(c, vsync);
}

// -- Signals -----------------------------------------------------------------------------------

/// `void PS2ExecMan_v05(PS2ExecMan* self)` (0x31aac8): release the frame semaphore if the main
/// thread is waiting for it.
pub fn ps2_exec_man_v05(c: &mut Cpu, this: u32) {
    if c.lw(this + WAITING) != 0 {
        give(c, frame);
    }
}

/// `void PS2ExecMan_v09(PS2ExecMan* self, int value)` (0x31acd8): hand the worker a job.
pub fn ps2_exec_man_v09(c: &mut Cpu, this: u32, value: u32) {
    c.sw(this + JOB, value as u64);
    give(c, job);
}

/// `int PS2ExecMan_v10(PS2ExecMan* self)` (0x31ad00): true when no job is pending.
pub fn ps2_exec_man_v10(c: &mut Cpu, this: u32) -> bool {
    c.lw(this + JOB) as u32 == 0
}

/// `void PS2ExecMan_VBlankSignal(void)` (0x31abd0), the VBlank-end handler: wake the VSync thread
/// unless a callback runs synchronously (`+0x4038`).
pub fn ps2_exec_man_vblank_signal(c: &mut Cpu) -> Flow {
    let exec = crate::appsync::call_get_exec_man_adapter(c)?;
    if c.lw(exec + VSYNC_BUSY) as u32 == 0 {
        give(c, vsync);
    }
    Ok(())
}

// -- Callback ----------------------------------------------------------------------------------

/// `WaitSema` of the callback semaphore outside a job: take the count, or halt (nothing could
/// give it while this thread holds the machine).
fn callback_wait(c: &mut Cpu, pc: u32) {
    if !take(c, callback) {
        (c.hooks.fatal)(
            c,
            pc,
            "PS2ExecMan: waiting for a callback semaphore nothing signals",
        );
    }
}

/// `int PS2ExecMan_WaitSema(PS2ExecMan* self)` (0x31aaf0): wait for the callback semaphore.
pub fn ps2_exec_man_wait_sema(c: &mut Cpu, _this: u32) {
    callback_wait(c, 0x0031_aaf0);
}

/// `void PS2ExecMan_RunCallbackSync(PS2ExecMan* self)` (0x31ab30): keep the VSync thread quiet
/// (`+0x4038`), then run the registered callback right here when this is the main thread, else
/// call the callback slot (slot 5) and wait for the callback semaphore. (The old body suspended
/// the worker first when it was not the caller: jobs are never preempted.)
pub fn ps2exec_run_callback_sync(c: &mut Cpu, this: u32) -> Flow {
    c.sw(this + VSYNC_BUSY, 1);
    if MAIN_THREAD_ID == c.lw(this + MAIN_THREAD) as u32 {
        crate::appsync::call_invoke_callback_adapter(c, this, 0)?;
    } else {
        gvcall(c, this, VT, SLOT_CALLBACK, &[])?;
        callback_wait(c, 0x0031_ab30);
    }
    Ok(())
}

/// `void PS2ExecMan_v14(PS2ExecMan* self)` (0x31ab10): give the callback semaphore, then sleep
/// for ever (the idle routine of a thread nothing creates any more). Halts after the signal.
pub fn ps2_exec_man_v14(c: &mut Cpu, _this: u32) {
    give(c, callback);
    (c.hooks.fatal)(
        c,
        0x0031_ab10,
        "PS2ExecMan_v14: a thread that sleeps for ever has no job",
    );
}

// -- VU0 context -------------------------------------------------------------------------------

/// `void PS2ExecMan_v11(PS2ExecMan* self)` (0x31a9d8): restore the VU0 context saved at init
/// when a job is pending.
pub fn ps2_exec_man_v11(c: &mut Cpu, this: u32) -> Flow {
    if c.lw(this + JOB) != 0 {
        gcall(c, VU0_RESTORE_CONTEXT, [this + VU0_CONTEXT])?;
    }
    Ok(())
}

/// `void PS2ExecMan_v12(PS2ExecMan* self)` (0x31aa18): save the VU0 context under the same
/// condition.
pub fn ps2_exec_man_v12(c: &mut Cpu, this: u32) -> Flow {
    if c.lw(this + JOB) != 0 {
        gcall(c, VU0_SAVE_CONTEXT, [this + VU0_CONTEXT])?;
    }
    Ok(())
}

// -- The threads as async functions ------------------------------------------------------------

/// `PS2ExecMan_WaitFrame` (0x31aa58), the main thread's frame wait: mark the manager waiting, run
/// the pre-wait hook (slot 11), wait for the frame semaphore (the VSync thread's callback gives
/// it through `v05`), clear the mark, drain the semaphore, run the post-wait hook (slot 12).
pub async fn wait_frame(cx: &mut Ctx, this: u32) -> Flow {
    let c = cx.cpu();
    c.sw(this + WAITING, 1);
    gvcall(c, this, VT, SLOT_PRE_WAIT, &[])?;
    wait(cx, frame).await;
    let c = cx.cpu();
    c.sw(this + WAITING, 0);
    c.state::<ExecSync>().frame = 0;
    gvcall(c, this, VT, SLOT_POST_WAIT, &[])?;
    Ok(())
}

/// `PS2ExecMan_VSyncThread` (0x31ac08): per VSync, run the application's VSync callback; end at
/// the shutdown flag.
pub async fn vsync_thread(cx: &mut Ctx, this: u32) {
    loop {
        vsync_wait(cx, this).await;
        let c = cx.cpu();
        if c.lw(this + SHUTDOWN) != 0 {
            return;
        }
        let result = crate::appsync::call_vsync_callback_adapter(c);
        if result.is_err() {
            let pc = c.pc;
            (c.hooks.fatal)(c, pc, "VSync application callback unwound");
            return;
        }
    }
}

/// `PS2ExecMan_WorkerThread` (0x31ac60): per job semaphore count, run the pending job (the
/// `vtable[0x10]` slot of the job object; a job with an async body in `natives` runs as a child
/// job, any other through `gcall`) and clear the slot; end at the shutdown flag.
pub async fn worker_thread(cx: &mut Ctx, this: u32, natives: &[(u32, JobFn)]) {
    loop {
        job_wait(cx, this).await;
        let c = cx.cpu();
        if c.lw(this + SHUTDOWN) != 0 {
            return;
        }
        let pending = c.lw(this + JOB) as u32;
        let vt = c.lw(pending) as u32;
        let delta = c.lh(vt + 0x10) as u32;
        let f = c.lw(vt + 0x14) as u32;
        let object = pending.wrapping_add(delta);
        match natives.iter().find(|(a, _)| *a == f) {
            Some((_, native)) => {
                cx.cpu().g[A0][0] = ssx3_ee_rt::cpu::sx(object);
                native(cx.child()).await;
            }
            None => {
                if gcall(cx.cpu(), f, [object]).is_err() {
                    return;
                }
            }
        }
        cx.cpu().sw(this + JOB, 0);
    }
}

// -- Register adapters -------------------------------------------------------------------------

fn halt_runs_as_job(c: &mut Cpu, what: &str) {
    let pc = c.pc;
    (c.hooks.fatal)(c, pc, what);
}

fn init_adapter(c: &mut Cpu) {
    adapt(c, init_adapter_entry)
}

fn init_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    ps2_exec_man_init(c, a.w(0))?;
    Ok(Out::VOID)
}

fn v03_adapter(c: &mut Cpu) {
    adapt(c, v03_adapter_entry)
}

fn v03_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    ps2_exec_man_v03(c, a.w(0));
    Ok(Out::VOID)
}

fn v05_adapter(c: &mut Cpu) {
    adapt(c, v05_adapter_entry)
}

fn v05_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    ps2_exec_man_v05(c, a.w(0));
    Ok(Out::VOID)
}

fn v09_adapter(c: &mut Cpu) {
    adapt(c, v09_adapter_entry)
}

fn v09_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    ps2_exec_man_v09(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn v10_adapter(c: &mut Cpu) {
    adapt(c, v10_adapter_entry)
}

fn v10_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(ps2_exec_man_v10(c, a.w(0)) as u32))
}

fn vblank_signal_adapter(c: &mut Cpu) {
    adapt(c, vblank_signal_adapter_entry)
}

fn vblank_signal_adapter_entry(c: &mut Cpu, _: &Args) -> Done {
    ps2_exec_man_vblank_signal(c)?;
    Ok(Out::VOID)
}

fn wait_sema_adapter(c: &mut Cpu) {
    adapt(c, wait_sema_adapter_entry)
}

fn wait_sema_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    ps2_exec_man_wait_sema(c, a.w(0));
    Ok(Out::VOID)
}

fn run_callback_sync_adapter(c: &mut Cpu) {
    adapt(c, run_callback_sync_adapter_entry)
}

fn run_callback_sync_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    ps2exec_run_callback_sync(c, a.w(0))?;
    Ok(Out::VOID)
}

fn v14_adapter(c: &mut Cpu) {
    ps2_exec_man_v14(c, abi::arg(c, 0));
}

fn v11_adapter(c: &mut Cpu) {
    adapt(c, v11_adapter_entry)
}

fn v11_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    ps2_exec_man_v11(c, a.w(0))?;
    Ok(Out::VOID)
}

fn v12_adapter(c: &mut Cpu) {
    adapt(c, v12_adapter_entry)
}

fn v12_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    ps2_exec_man_v12(c, a.w(0))?;
    Ok(Out::VOID)
}

/// `SSXApp_SetMainThreadPriority` (0x31a6b8): there is no thread priority.
fn set_main_thread_priority_adapter(c: &mut Cpu) {
    ret(c);
}

fn vsync_thread_adapter(c: &mut Cpu) {
    halt_runs_as_job(
        c,
        "PS2ExecMan_VSyncThread runs as a job (execman::vsync_thread)",
    );
}

fn worker_thread_adapter(c: &mut Cpu) {
    halt_runs_as_job(
        c,
        "PS2ExecMan_WorkerThread runs as a job (execman::worker_thread)",
    );
}

fn wait_frame_adapter(c: &mut Cpu) {
    halt_runs_as_job(
        c,
        "PS2ExecMan_WaitFrame runs as a job (execman::wait_frame)",
    );
}

/// `PS2ExecMan_v06` (0x320b08): the calling thread's id (`GetThreadId`).
pub fn ps2_exec_man_v06(c: &mut Cpu) -> u32 {
    (c.hooks.thread_id)(c)
}

fn v06_adapter(c: &mut Cpu) {
    adapt(c, v06_adapter_entry)
}

fn v06_adapter_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(ps2_exec_man_v06(c)))
}

/// `ssx_PowerOffThread` (0x3198a0): never started. `ssx_InstallPowerOffHandler` registers the
/// power-off callback without a thread (#411): the callback does what the thread did.
fn power_off_thread_adapter(c: &mut Cpu) {
    halt_runs_as_job(
        c,
        "ssx_PowerOffThread never started: the power-off callback does its work",
    );
}

/// `bxIop_onPowerOff` (0x319910): the console's power button. It woke the power-off thread,
/// which shut down dev9 and powered the console off; the machine stops the way `Exit` does.
fn power_off_signal_sema_adapter(c: &mut Cpu) {
    let _ = c.firmware(ssx3_ee_rt::Firmware::Exit { code: 0 });
}

/// The replacements of this unit: (address, register adapter, name).
/// SSXApp_SetMainThreadPriority called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_main_thread_priority_adapter(
    c: &mut Cpu,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0031a6b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(set_main_thread_priority_adapter)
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
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0031_a6d8, init_adapter, "PS2ExecMan_Init"),
    (
        0x0031_abd0,
        vblank_signal_adapter,
        "PS2ExecMan_VBlankSignal",
    ),
    (0x0031_aac8, v05_adapter, "PS2ExecMan_v05"),
    (0x0031_acd8, v09_adapter, "PS2ExecMan_v09"),
    (0x0031_ad00, v10_adapter, "PS2ExecMan_v10"),
    (0x0031_a920, v03_adapter, "PS2ExecMan_v03"),
    (0x0031_aaf0, wait_sema_adapter, "PS2ExecMan_WaitSema"),
    (0x0031_ab10, v14_adapter, "PS2ExecMan_v14"),
    (
        0x0031_a6b8,
        set_main_thread_priority_adapter,
        "SSXApp_SetMainThreadPriority",
    ),
    (0x0031_a9d8, v11_adapter, "PS2ExecMan_v11"),
    (0x0031_aa18, v12_adapter, "PS2ExecMan_v12"),
    (
        0x0031_ab30,
        run_callback_sync_adapter,
        "PS2ExecMan_RunCallbackSync",
    ),
    (0x0031_ac08, vsync_thread_adapter, "PS2ExecMan_VSyncThread"),
    (
        0x0031_ac60,
        worker_thread_adapter,
        "PS2ExecMan_WorkerThread",
    ),
    (0x0031_aa58, wait_frame_adapter, "PS2ExecMan_WaitFrame"),
    (0x0032_0b08, v06_adapter, "PS2ExecMan_v06"),
    (0x0031_98a0, power_off_thread_adapter, "ssx_PowerOffThread"),
    (
        0x0031_9910,
        power_off_signal_sema_adapter,
        "ssx_PowerOffSignalSema",
    ),
];

// -- Tests -------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, boundary_mapped, kernel_map, stub_name};
    use crate::difftest::{DATA, GAME_GP, Rng, run_job};
    use std::cell::Cell;
    use std::ops::Range;

    /// Where the fixtures put the manager, and the application object `App_GetExecMan` reads.
    const THIS: u32 = DATA + 0x2_0000;
    const APP: u32 = DATA + 0x1000;

    /// The old body's kernel calls the way the typed side does without them: the main thread's
    /// `ReferThreadStatus` block carries its priority, `SuspendThread` is gone, a poll finds no
    /// count (the drain ends); the rest as [`kernel_map`].
    fn exec_map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        match stub_name(r[0] as u32) {
            Some("ReferThreadStatus") => {
                c.bus.write32(r[2] as u32 + 0x18, MAIN_THREAD_PRIORITY);
                Map::Drop(0x10)
            }
            Some("SuspendThread") => Map::Drop(0),
            Some("PollSema") => Map::Drop(u64::MAX),
            // `Init`'s memsets of its stack parameter blocks.
            None if r[0] as u32 == 0x0041_6210 => Map::Drop(r[1]),
            _ => kernel_map(c, r),
        }
    }

    /// [`exec_map`], and `PS2ExecMan_WaitSema` (called directly by the typed side) dropped.
    fn callback_map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        if r[0] as u32 == 0x0031_aaf0 {
            return Map::Drop(0);
        }
        exec_map(c, r)
    }

    /// A machine with the manager at [`THIS`]: random words in its fields; bit 0 of the seed
    /// sets the waiting flag, bit 1 a pending job, bit 2 the VSync-busy flag, bit 3 makes the
    /// main thread id differ from 1. A slot table of fake methods at `+8`.
    fn world(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let mut r = fakes::machine(c, seed, salt, 0);
        c.g[A0][0] = THIS as u64;
        c.bus.write32(GAME_GP + 0x2a74, APP);
        c.bus.write32(APP + 8, THIS);
        let flag = |r: &mut Rng, bit: u32| {
            let v = r.next_u32() | 1;
            if seed >> bit & 1 == 0 { 0 } else { v }
        };
        let vt = fakes::vtable(c, &mut r, &[0x28, 0x58, 0x60]);
        c.bus.write32(THIS + VT, vt);
        let waiting = flag(&mut r, 0);
        c.bus.write32(THIS + WAITING, waiting);
        let pending = flag(&mut r, 1);
        c.bus.write32(THIS + JOB, pending);
        let busy = flag(&mut r, 2);
        c.bus.write32(THIS + VSYNC_BUSY, busy);
        let main = if seed >> 3 & 1 == 0 {
            1
        } else {
            r.next_u32() | 2
        };
        c.bus.write32(THIS + MAIN_THREAD, main);
        let id = r.next_u32();
        c.bus.write32(THIS + INTC_ID, id);
        let a1 = r.next_u32();
        c.g[A1][0] = a1 as u64;
        // The callback semaphore has a count for the typed side's wait.
        c.state::<ExecSync>().callback = 1;
        r
    }

    /// The kernel object ids the old body wrote into the manager (and `gp+0xddc`).
    fn ids() -> Vec<Range<u32>> {
        vec![
            THIS + CALLBACK_SEMA..THIS + CALLBACK_SEMA + 4,
            THIS + FRAME_SEMA..THIS + FRAME_SEMA + 4,
            THIS + VSYNC_THREAD..THIS + VSYNC_SEMA + 4,
            THIS + WORKER_THREAD..THIS + JOB_SEMA + 4,
            GAME_GP + 0xddc..GAME_GP + 0xde0,
        ]
    }

    /// One boundary test per function; the seeds vary the flags of [`world`], so each takes both
    /// sides of its conditions (VU0 save/restore on and off with the pending job, the signal
    /// with and without the waiting / busy flag, the main-thread and the other-thread arm of
    /// `RunCallbackSync`).
    fn matches(typed: GuestFn, entry: u32, skip: &[Range<u32>]) {
        matches_with(typed, entry, skip, exec_map);
    }

    /// [`matches`] with a map.
    fn matches_with(typed: GuestFn, entry: u32, skip: &[Range<u32>], map: fakes::MapFn) {
        boundary_mapped(
            typed,
            16,
            &|c, seed| {
                world(c, seed, entry.into());
                c.pc = entry;
            },
            map,
            skip,
        );
    }

    #[test]
    fn init_matches() {
        matches(init_adapter, 0x31a6d8, &ids());
    }

    #[test]
    fn v03_matches() {
        matches(v03_adapter, 0x31a920, &[]);
    }

    #[test]
    fn v05_matches() {
        matches(v05_adapter, 0x31aac8, &[]);
    }

    #[test]
    fn v09_matches() {
        matches(v09_adapter, 0x31acd8, &[]);
    }

    #[test]
    fn v10_matches() {
        matches(v10_adapter, 0x31ad00, &[]);
        // The result: the old body's `v0` against the typed one (in a replay the typed one is
        // its recorded outcome).
        for seed in 0..16 {
            let run = |f: GuestFn| {
                let mut c = crate::difftest::fresh();
                world(&mut c, seed, 0x31ad00);
                f(&mut c);
                c.g[V0][0] as u32
            };
            use crate::difftest::vectors::{Digest, check_outcome};
            let mut d = Digest::default();
            d.u64(run(v10_adapter) as u64);
            check_outcome(seed, &d);
        }
    }

    #[test]
    fn vblank_signal_matches() {
        matches(vblank_signal_adapter, 0x31abd0, &[]);
    }

    #[test]
    fn wait_sema_matches() {
        matches(wait_sema_adapter, 0x31aaf0, &[]);
    }

    #[test]
    fn set_main_thread_priority_matches() {
        matches(set_main_thread_priority_adapter, 0x31a6b8, &[]);
    }

    #[test]
    fn v11_matches() {
        matches(v11_adapter, 0x31a9d8, &[]);
    }

    #[test]
    fn v12_matches() {
        matches(v12_adapter, 0x31aa18, &[]);
    }

    #[test]
    fn run_callback_sync_matches() {
        matches_with(run_callback_sync_adapter, 0x31ab30, &[], callback_map);
    }

    /// `PS2ExecMan_WaitFrame`: the old body waits through `WaitSema` (dropped) and drains with
    /// `PollSema` (answers "no count"); the typed one takes the frame count it is given.
    #[test]
    fn wait_frame_matches() {
        fn typed(c: &mut Cpu) {
            let this = abi::arg(c, 0);
            let ra = c.g[RA][0] as u32;
            c.state::<ExecSync>().frame = 3;
            let returned = std::rc::Rc::new(Cell::new(false));
            let done = returned.clone();
            run_job(c, move |mut cx| async move {
                done.set(wait_frame(&mut cx, this).await.is_ok());
            });
            // Back to the caller, as the old body returns (an unwound call leaves `pc` where
            // the unwind put it).
            if returned.get() {
                c.pc = ra;
            }
        }
        // The old body is dispatcher-shaped: it must be entered at its own address.
        matches_with(typed, 0x31aa58, &[], exec_map);
    }

    // -- Direct tests (no old body to compare: the threads loop until shutdown, v14 for ever) --

    thread_local! {
        static FATALS: Cell<u32> = const { Cell::new(0) };
    }

    fn count_fatal(_: &mut Cpu, _: u32, _: &str) {
        FATALS.with(|f| f.set(f.get() + 1));
    }

    fn fatals() -> u32 {
        FATALS.with(Cell::get)
    }

    #[test]
    fn signals_move_the_counters() {
        let mut c = crate::difftest::fresh();
        world(&mut c, 0b0001, 1); // waiting set, no VSync busy
        c.bus.write32(THIS + VSYNC_BUSY, 0);
        let wakes = c.state.wakes;
        ps2_exec_man_v05(&mut c, THIS);
        assert_eq!(c.state::<ExecSync>().frame, 1);
        c.bus.write32(THIS + WAITING, 0);
        ps2_exec_man_v05(&mut c, THIS);
        assert_eq!(c.state::<ExecSync>().frame, 1, "not waiting: no signal");
        ps2_exec_man_v09(&mut c, THIS, 0x1234);
        assert_eq!(c.state::<ExecSync>().job, 1);
        assert_eq!(c.lw(THIS + JOB) as u32, 0x1234);
        assert!(!ps2_exec_man_v10(&mut c, THIS));
        assert!(c.state.wakes > wakes);
        // The VBlank handler: the VSync count goes up unless the busy flag is set.
        ps2_exec_man_vblank_signal(&mut c).unwrap();
        assert_eq!(c.state::<ExecSync>().vsync, 1);
        c.bus.write32(THIS + VSYNC_BUSY, 1);
        ps2_exec_man_vblank_signal(&mut c).unwrap();
        assert_eq!(c.state::<ExecSync>().vsync, 1);
        // Shutdown wakes both threads and sets the flag.
        c.hooks.remove_handler = |_, _, _| 0;
        c.hooks.irq_enable = |_, _, _, _| true;
        ps2_exec_man_v03(&mut c, THIS);
        assert_eq!(c.lw(THIS + SHUTDOWN) as u32, 1);
        assert_eq!(c.state::<ExecSync>().job, 2);
        assert_eq!(c.state::<ExecSync>().vsync, 2);
    }

    fn tid1(_: &mut Cpu) -> u32 {
        1
    }

    /// `GetThreadId` is answered `1` on the old side (`kernel_map`), by the hook on the typed one.
    #[test]
    fn v06_matches() {
        boundary_mapped(
            v06_adapter,
            4,
            &|c, seed| {
                c.pc = 0x0032_0b08;
                world(c, seed, 0x320b08);
                c.hooks.thread_id = tid1;
            },
            exec_map,
            &[],
        );
        let mut c = crate::difftest::fresh();
        c.hooks.thread_id = tid1;
        assert_eq!(ps2_exec_man_v06(&mut c), 1);
    }

    #[test]
    fn power_off_thread_halts_and_the_callback_exits() {
        let mut c = crate::difftest::fresh();
        c.hooks.fatal = count_fatal;
        let before = fatals();
        power_off_thread_adapter(&mut c);
        assert_eq!(fatals(), before + 1);
        thread_local!(static CALLS: std::cell::RefCell<Vec<ssx3_ee_rt::Firmware>> =
            const { std::cell::RefCell::new(Vec::new()) });
        fn log(_: &mut Cpu, call: ssx3_ee_rt::Firmware) -> Option<i64> {
            CALLS.with(|v| v.borrow_mut().push(call));
            None
        }
        c.hooks.firmware = log;
        power_off_signal_sema_adapter(&mut c);
        assert_eq!(fatals(), before + 1);
        let calls = CALLS.with(|v| v.borrow().clone());
        assert_eq!(calls, [ssx3_ee_rt::Firmware::Exit { code: 0 }]);
    }

    #[test]
    fn v14_signals_then_halts() {
        let mut c = crate::difftest::fresh();
        c.hooks.fatal = count_fatal;
        let before = fatals();
        ps2_exec_man_v14(&mut c, THIS);
        assert_eq!(c.state::<ExecSync>().callback, 1);
        assert_eq!(fatals(), before + 1);
    }

    #[test]
    fn callback_wait_takes_a_count_or_halts() {
        let mut c = crate::difftest::fresh();
        c.hooks.fatal = count_fatal;
        let before = fatals();
        c.state::<ExecSync>().callback = 1;
        ps2_exec_man_wait_sema(&mut c, THIS);
        assert_eq!(c.state::<ExecSync>().callback, 0);
        assert_eq!(fatals(), before);
        ps2_exec_man_wait_sema(&mut c, THIS);
        assert_eq!(fatals(), before + 1);
    }

    /// The waits take a count that arrives a poll later; `frame_wait` marks, clears and drains.
    #[test]
    fn waits_take_counts_across_polls() {
        let mut c = crate::difftest::fresh();
        let mut ex = ssx3_ee_rt::exec::Executor::new();
        ex.spawn(&mut c, 0, None, |mut cx| async move {
            frame_wait(&mut cx, THIS).await;
            vsync_wait(&mut cx, THIS).await;
            job_wait(&mut cx, THIS).await;
        });
        assert_eq!(ex.pending(), 1);
        assert_eq!(c.lw(THIS + WAITING) as u32, 1, "marked while waiting");
        c.state::<ExecSync>().frame = 5;
        ex.poll(&mut c);
        assert_eq!(c.lw(THIS + WAITING) as u32, 0);
        assert_eq!(c.state::<ExecSync>().frame, 0, "drained");
        c.state::<ExecSync>().vsync = 1;
        c.state::<ExecSync>().job = 1;
        ex.poll(&mut c);
        assert_eq!(ex.pending(), 0);
        assert_eq!(c.state::<ExecSync>().vsync, 0);
        assert_eq!(c.state::<ExecSync>().job, 0);
    }

    fn native_job(mut cx: Ctx) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()>>> {
        Box::pin(async move {
            let c = cx.cpu();
            let a0 = c.g[A0][0] as u32;
            c.sw(DATA + 0x500, a0 as u64);
        })
    }

    /// The worker runs a guest job through `gcall` and a native one as a child job, clears the
    /// slot after each and ends at the shutdown flag.
    #[test]
    fn worker_runs_jobs_and_ends_on_shutdown() {
        const NATIVE: u32 = fakes::FAKE + 0x100;
        let mut c = crate::difftest::fresh();
        world(&mut c, 0, 7);
        c.bus.write32(THIS + SHUTDOWN, 0);
        c.bus.write32(THIS + JOB, 0);
        c.state::<ExecSync>().job = 0;
        // A job object whose method (slot 0x10) is `f`, with this-delta `delta`.
        let make = |c: &mut Cpu, f: u32, delta: i16| {
            let (obj, vt) = (DATA + 0x700, DATA + 0x600);
            c.bus.write32(obj, vt);
            c.bus.write16(vt + 0x10, delta as u16);
            c.bus.write32(vt + 0x14, f);
        };
        let mut ex = ssx3_ee_rt::exec::Executor::new();
        ex.spawn(&mut c, 0, None, |mut cx| async move {
            worker_thread(&mut cx, THIS, &[(NATIVE, native_job)]).await;
        });
        assert_eq!(ex.pending(), 1, "no job yet: waiting");
        // A guest job.
        make(&mut c, fakes::FAKE, 0x10);
        ps2_exec_man_v09(&mut c, THIS, DATA + 0x700);
        ex.poll(&mut c);
        assert_eq!(c.lw(THIS + JOB) as u32, 0, "slot cleared");
        assert_eq!(c.bus.read32(fakes::LOG_COUNT), 1, "one guest call");
        // A native job.
        make(&mut c, NATIVE, 0x20);
        ps2_exec_man_v09(&mut c, THIS, DATA + 0x700);
        ex.poll(&mut c);
        assert_eq!(c.lw(THIS + JOB) as u32, 0);
        assert_eq!(
            c.bus.read32(DATA + 0x500),
            DATA + 0x720,
            "a0 is the adjusted object"
        );
        // Shutdown ends it without running anything.
        c.bus.write32(THIS + SHUTDOWN, 1);
        ps2_exec_man_v09(&mut c, THIS, 0);
        ex.poll(&mut c);
        assert_eq!(ex.pending(), 0);
    }

    /// The VSync thread waits for a count and ends at the shutdown flag without calling the
    /// application.
    #[test]
    fn vsync_thread_ends_on_shutdown() {
        let mut c = crate::difftest::fresh();
        world(&mut c, 0, 8);
        c.bus.write32(THIS + SHUTDOWN, 1);
        let mut ex = ssx3_ee_rt::exec::Executor::new();
        ex.spawn(&mut c, 0, None, |mut cx| async move {
            vsync_thread(&mut cx, THIS).await;
        });
        assert_eq!(ex.pending(), 1, "waits for the VSync count");
        c.state::<ExecSync>().vsync = 1;
        ex.poll(&mut c);
        assert_eq!(ex.pending(), 0);
    }
}
