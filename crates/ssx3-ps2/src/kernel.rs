//! What is left of the EE kernel (the PS2 BIOS syscall layer) once the game is native
//! (`docs/plans/single-loop.md`, milestone C3).
//!
//! There are no kernel threads, semaphores or alarms: the game's loops are async jobs
//! ([`ssx3_ee_rt::exec`]) the frame driver polls ([`run_steps`]), its handshakes are counters in
//! typed machine state, and its interrupt handlers are Rust functions routed by cause
//! ([`Hooks::add_handler`](ssx3_ee_rt::Hooks)). What remains here: the job registry and the
//! poll, the interrupt routing, nested guest calls on the kernel stack ([`run_handler`],
//! [`run_guest`]), the boot thread's stack and heap (`InitMainThread`, `InitHeap`,
//! `EndOfHeap`) and the syscalls that are hardware or firmware settings (`SetGsCrt`,
//! `GsPutIMR`, the SIF registers, the OSD configuration). A thread, semaphore, alarm or handler
//! syscall halts with a message: nothing in the game makes one any more.

use std::collections::BTreeMap;

use crate::cpu::{Cpu, UNWIND, sx};
use ssx3_ee_rt::Firmware;
use ssx3_ee_rt::exec::Regs;

/// Fake return address for nested handler calls; never translated code.
pub const HANDLER_RETURN: u32 = 0x0000_1000;
/// Where `pc` points when the machine stopped (with [`UNWIND`]).
pub const IDLE: u32 = 0x0000_1010;
/// Return address given to the boot thread (falling off the entry ends the game).
pub const THREAD_EXIT: u32 = 0x0000_1020;
const KERNEL_STACK_TOP: u32 = 0x0008_0000;
/// What `InitMainThread` keeps free at the top of the stack (the kernel's context save area).
const CONTEXT_RESERVE: u32 = 0x2A0;

/// An interrupt handler routed to a native function.
#[derive(Clone, Copy)]
pub struct Handler {
    pub id: i32,
    pub cause: u32,
    pub address: u32,
    pub arg: u32,
    /// Global base of the registering job, for calls into legacy code.
    pub gp: u64,
}

pub struct Kernel {
    pub intc_handlers: Vec<Handler>,
    pub dmac_handlers: Vec<Handler>,
    /// The job being polled (its id; 0 between polls): what `GetThreadId` answers.
    pub current: i32,
    next_handler: i32,
    /// The last id [`start_job_hook`] handed out.
    pub next_job: i32,
    /// The stacks the started jobs run on: (top, size), the size a bound (the jobs' stacks are
    /// at most 0x10000 bytes) for the state log.
    pub job_stacks: Vec<(u32, u32)>,
    /// The ids of the jobs still running, as of the last poll and the starts since.
    live_jobs: Vec<i32>,
    /// Jobs ended by [`end_job_hook`], dropped at the next poll boundary.
    ended_jobs: Vec<i32>,
    pub in_handler: bool,
    pub vsync_flag: u32,
    pub vsync_data: u32,
    osd_config: u32,
    pub boot_argc: u32,
    pub boot_argv: u32,
    /// The boot thread's stack (`InitMainThread`) and heap end (`InitHeap`).
    pub main_stack: u32,
    pub main_stack_size: u32,
    pub heap: u32,
    pub trace_syscalls: bool,
    pub trace_threads: bool,
    pub halted: Option<String>,
    pub syscall_counts: BTreeMap<u32, u64>,
    /// Interrupt handler runs per (DMAC?, cause, handler address).
    pub handler_counts: BTreeMap<(bool, u32, u32), u64>,
    /// Sound driver replies (`opt`, `kind`) waiting for interrupts to be enabled: the user
    /// command 1 handler runs on them (see `snd_native::reply`).
    pub user_cmds: std::collections::VecDeque<(u32, u32)>,
}

impl Default for Kernel {
    fn default() -> Self {
        Self::new()
    }
}

impl Kernel {
    pub fn new() -> Self {
        Self {
            intc_handlers: Vec::new(),
            dmac_handlers: Vec::new(),
            current: 0,
            next_handler: 1,
            next_job: 0,
            job_stacks: Vec::new(),
            live_jobs: Vec::new(),
            ended_jobs: Vec::new(),
            in_handler: false,
            vsync_flag: 0,
            vsync_data: 0,
            osd_config: 0,
            boot_argc: 0,
            boot_argv: 0,
            main_stack: 0,
            main_stack_size: 0,
            heap: 0,
            trace_syscalls: ssx3_core::config::var("SSX3_TRACE_SYSCALLS").is_some(),
            trace_threads: ssx3_core::config::var("SSX3_TRACE_THREADS").is_some(),
            halted: None,
            syscall_counts: BTreeMap::new(),
            handler_counts: BTreeMap::new(),
            user_cmds: std::collections::VecDeque::new(),
        }
    }
}

/// A handler written in Rust: the machine, the interrupt cause and the argument it was
/// installed with; the guest's `v0`.
pub type NativeHandler = fn(&mut Cpu, u32, u32) -> u32;

static NATIVE_HANDLERS: std::sync::Mutex<Vec<(u32, NativeHandler)>> =
    std::sync::Mutex::new(Vec::new());

/// Handlers installed with the entry address `entry` ([`add_handler_hook`]) run as `handler`.
pub fn register_native_handler(entry: u32, handler: NativeHandler) {
    let mut v = NATIVE_HANDLERS.lock().unwrap();
    v.retain(|(e, _)| *e != entry);
    v.push((entry, handler));
}

pub fn native_handler(entry: u32) -> Option<NativeHandler> {
    NATIVE_HANDLERS
        .lock()
        .unwrap()
        .iter()
        .find(|(e, _)| *e == entry)
        .map(|(_, h)| *h)
}

/// An async job (`ssx3_ee_rt::exec`).
pub use ssx3_ee_rt::exec::JobFn;

static THREAD_JOBS: std::sync::Mutex<Vec<(u32, JobFn)>> = std::sync::Mutex::new(Vec::new());

/// The game's loop at `entry` (what was a thread's entry) runs as the async job `job`
/// ([`start_job_hook`], and the boot thread's entry at boot).
pub fn register_thread_job(entry: u32, job: JobFn) {
    let mut v = THREAD_JOBS.lock().unwrap();
    v.retain(|(e, _)| *e != entry);
    v.push((entry, job));
}

pub fn thread_job(entry: u32) -> Option<JobFn> {
    THREAD_JOBS
        .lock()
        .unwrap()
        .iter()
        .find(|(e, _)| *e == entry)
        .map(|(_, j)| *j)
}

/// Spawn `job` with id `id` and the registers of `c` as they are now; it first runs at the
/// next poll.
fn spawn(c: &mut Cpu, id: i32, job: JobFn) {
    let mut jobs = std::mem::take(&mut m!(c).jobs);
    jobs.spawn_idle(c, id, None, job);
    jobs.absorb(&mut m!(c).jobs);
    m!(c).jobs = jobs;
}

/// Start the boot thread's code as a job (id 1): it runs from the next poll, with the
/// registers `boot` set.
pub fn start_main_job(c: &mut Cpu, job: JobFn) {
    spawn(c, 1, job);
    m!(c).kernel.live_jobs.push(1);
}

/// `Hooks::thread_id`: the job being polled.
pub fn thread_id_hook(c: &mut Cpu) -> u32 {
    m!(c).kernel.current as u32
}

/// `Hooks::add_handler`: route `cause` (a DMAC channel when `dmac`) to the native handler of
/// `entry`; its id. An entry with no native handler halts.
pub fn add_handler_hook(c: &mut Cpu, dmac: bool, cause: u32, entry: u32, arg: u32) -> i32 {
    if native_handler(entry).is_none() {
        let msg = format!("handler {entry:#010x} for cause {cause} has no native version");
        let pc = c.pc;
        crate::machine::fatal(c, pc, &msg);
        return -1;
    }
    let gp = c.g[28][0];
    let k = &mut m!(c).kernel;
    let h = Handler {
        id: k.next_handler,
        cause,
        address: entry,
        arg,
        gp,
    };
    k.next_handler += 1;
    if dmac {
        k.dmac_handlers.push(h);
    } else {
        k.intc_handlers.push(h);
    }
    h.id
}

/// `Hooks::remove_handler`. We infer the count from the two users of RemoveIntcHandler:
/// sound unmasks for a positive result, the USB keyboard masks for zero.
pub fn remove_handler_hook(c: &mut Cpu, dmac: bool, id: i32) -> i32 {
    let k = &mut m!(c).kernel;
    let list = if dmac {
        &mut k.dmac_handlers
    } else {
        &mut k.intc_handlers
    };
    let Some(index) = list.iter().position(|h| h.id == id) else {
        return -1;
    };
    let cause = list.remove(index).cause;
    list.iter().filter(|h| h.cause == cause).count() as i32
}

/// `Hooks::irq_enable`: (un)mask INTC cause or DMAC channel `n`; true when that changed it.
pub fn irq_enable_hook(c: &mut Cpu, dmac: bool, n: u32, enable: bool) -> bool {
    let hw = &mut m!(c).hw;
    let (reg, bit) = if dmac {
        (&mut hw.d_stat, 1u32 << (16 + (n & 15)))
    } else {
        (&mut hw.i_mask, 1u32 << (n & 31))
    };
    let was = *reg & bit != 0;
    if enable {
        *reg |= bit;
    } else {
        *reg &= !bit;
    }
    hw.irq_dirty = true;
    was != enable
}

/// Job ids handed out by [`start_job_hook`] (above the boot job's 1).
const FIRST_JOB_ID: i32 = 0x100;

/// `Hooks::start_job`: spawn the job registered for `entry` with `arg` in `a0` and the given
/// `gp` and `sp`; its id. An entry with no job halts.
pub fn start_job_hook(c: &mut Cpu, entry: u32, arg: u32, gp: u32, sp: u32) -> i32 {
    let Some(job) = thread_job(entry) else {
        let msg =
            format!("no job is registered for entry {entry:#010x} (docs/plans/single-loop.md)");
        let pc = c.pc;
        crate::machine::fatal(c, pc, &msg);
        return -1;
    };
    let id = {
        let k = &mut m!(c).kernel;
        k.next_job = k.next_job.max(FIRST_JOB_ID) + 1;
        k.next_job
    };
    m!(c).kernel.job_stacks.push((sp, sp.min(0x1_0000)));
    let host = Regs::of(c);
    c.g[4][0] = sx(arg);
    c.g[28][0] = sx(gp);
    c.g[29][0] = sx(sp);
    c.g[31][0] = sx(THREAD_EXIT);
    c.pc = entry;
    spawn(c, id, job);
    m!(c).kernel.live_jobs.push(id);
    host.load(c);
    id
}

/// `Hooks::end_job`: end job `id` unfinished (`EAThread_Destroy`, `EAThread_Exit`).
pub fn end_job_hook(c: &mut Cpu, id: i32) -> bool {
    let k = &mut m!(c).kernel;
    let alive = k.live_jobs.contains(&id) && !k.ended_jobs.contains(&id);
    if alive {
        k.ended_jobs.push(id);
    }
    drop_ended(c);
    alive
}

/// `Hooks::job_alive`.
pub fn job_alive_hook(c: &mut Cpu, id: i32) -> bool {
    let k = &m!(c).kernel;
    k.live_jobs.contains(&id) && !k.ended_jobs.contains(&id)
}

/// Drop the ended jobs that are not being polled (the job being polled goes when its poll
/// returns: [`poll_jobs`]).
fn drop_ended(c: &mut Cpu) {
    let ended = std::mem::take(&mut m!(c).kernel.ended_jobs);
    let current = m!(c).kernel.current;
    m!(c).jobs.end_where(|t| t != current && ended.contains(&t));
    m!(c).kernel.ended_jobs = ended;
}

/// Poll the jobs once each, in spawn order; the one being polled is [`Kernel::current`].
fn poll_jobs(c: &mut Cpu) {
    if m!(c).jobs.pending() == 0 {
        return;
    }
    let mut jobs = std::mem::take(&mut m!(c).jobs);
    let frame = m!(c).sched.frames;
    jobs.poll_at(c, frame, &mut |c, id, entering| {
        m!(c).kernel.current = if entering { id } else { 0 };
    });
    jobs.absorb(&mut m!(c).jobs);
    let ended = std::mem::take(&mut m!(c).kernel.ended_jobs);
    jobs.end_where(|t| ended.contains(&t));
    m!(c).kernel.live_jobs = jobs.tags().collect();
    m!(c).jobs = jobs;
}

/// Poll the jobs until a round wakes nothing (a counter one job gives may let a job polled
/// earlier in the round go on: `Cpu::wake`).
pub fn run_steps(c: &mut Cpu) {
    loop {
        let before = c.state.wakes;
        poll_jobs(c);
        if m!(c).kernel.halted.is_some() || c.state.wakes == before {
            return;
        }
    }
}

fn arg(c: &Cpu, i: usize) -> u32 {
    c.g[4 + i][0] as u32
}

fn ret(c: &mut Cpu, v: i64) {
    c.g[2][0] = v as u64;
}

/// Run the native handler of `address` as an interrupt would: on the kernel stack, interrupts
/// off, the interrupted registers saved and restored. Returns the handler's `v0`.
pub fn run_handler(c: &mut Cpu, address: u32, cause: u32, arg: u32) -> u32 {
    run_handler_with_gp(c, address, cause, arg, c.g[28][0])
}

fn run_handler_with_gp(c: &mut Cpu, address: u32, cause: u32, arg: u32, gp: u64) -> u32 {
    let Some(native) = native_handler(address) else {
        let msg = format!("interrupt handler {address:#010x} has no native version");
        let pc = c.pc;
        crate::machine::fatal(c, pc, &msg);
        return 0;
    };
    let saved = Regs::of(c);
    let nested = m!(c).kernel.in_handler;
    m!(c).kernel.in_handler = true;
    let status = c.cop0[12];
    c.cop0[12] = (status & !0x10001) | 2;
    c.g[28][0] = gp;
    c.g[29][0] = sx(KERNEL_STACK_TOP - if nested { 0x4000 } else { 0 });
    c.g[31][0] = sx(HANDLER_RETURN);
    c.depth = 0;
    let result = native(c, cause, arg);
    saved.load(c);
    c.cop0[12] = status;
    m!(c).kernel.in_handler = nested;
    result
}

/// Run guest code at `address` to completion as a nested call on the kernel stack (the DMA
/// kick's display flip and phase-2 callback). Returns `$v0`.
pub fn run_guest(c: &mut Cpu, address: u32, a: [u32; 4], gp: u32) -> u32 {
    let saved = Regs::of(c);
    let nested = m!(c).kernel.in_handler;
    m!(c).kernel.in_handler = true;
    let status = c.cop0[12];
    c.cop0[12] = (status & !0x10001) | 2;
    for (i, v) in a.iter().enumerate() {
        c.g[4 + i][0] = sx(*v);
    }
    if gp != 0 {
        c.g[28][0] = sx(gp);
    }
    c.g[29][0] = sx(KERNEL_STACK_TOP - if nested { 0x4000 } else { 0 });
    c.g[31][0] = sx(HANDLER_RETURN);
    c.pc = address;
    c.depth = 0;
    crate::machine::run_nested(c, HANDLER_RETURN);
    let result = c.g[2][0] as u32;
    saved.load(c);
    c.cop0[12] = status;
    m!(c).kernel.in_handler = nested;
    result
}

pub fn interrupts_enabled(c: &Cpu) -> bool {
    let s = c.cop0[12];
    (s & 0x10001) == 0x10001 && s & 6 == 0
}

/// Deliver pending interrupts to their handlers, then run the kick steps they asked for.
/// Called from [`crate::machine::service_events`] outside handlers.
pub fn service(c: &mut Cpu) {
    if m!(c).kernel.in_handler {
        return;
    }
    if interrupts_enabled(c) {
        while let Some((opt, kind)) = m!(c).kernel.user_cmds.pop_front() {
            run_handler(c, crate::snd_native::USER_CMD1_HANDLER, opt, kind);
        }
        for _ in 0..16 {
            let intc = m!(c).hw.intc_pending();
            let dmac = m!(c).hw.dmac_pending();
            if intc == 0 && dmac == 0 {
                break;
            }
            if dmac != 0 {
                let chn = dmac.trailing_zeros();
                m!(c).hw.d_stat &= !(1 << chn);
                let hs: Vec<Handler> = m!(c)
                    .kernel
                    .dmac_handlers
                    .iter()
                    .filter(|h| h.cause == chn)
                    .copied()
                    .collect();
                for h in hs {
                    *m!(c)
                        .kernel
                        .handler_counts
                        .entry((true, chn, h.address))
                        .or_default() += 1;
                    if (run_handler_with_gp(c, h.address, chn, h.arg, h.gp) as i32) < 0 {
                        break;
                    }
                }
                if chn == 5 {
                    crate::sif::packet_processed(c);
                }
            } else {
                let cause = intc.trailing_zeros();
                m!(c).hw.i_stat &= !(1 << cause);
                let hs: Vec<Handler> = m!(c)
                    .kernel
                    .intc_handlers
                    .iter()
                    .filter(|h| h.cause == cause)
                    .copied()
                    .collect();
                for h in hs {
                    *m!(c)
                        .kernel
                        .handler_counts
                        .entry((false, cause, h.address))
                        .or_default() += 1;
                    if (run_handler_with_gp(c, h.address, cause, h.arg, h.gp) as i32) < 0 {
                        break;
                    }
                }
            }
        }
    }
    crate::kick::service(c);
}

/// Called at VBlank start (SetVSyncFlag support).
pub fn on_vblank_start(c: &mut Cpu) {
    let flag = m!(c).kernel.vsync_flag;
    if flag == 0 {
        return;
    }
    c.bus.write32(flag, 1);
    if m!(c).kernel.vsync_data != 0 {
        let csr = m!(c).hw.gs.read_priv(0x1000);
        let d = m!(c).kernel.vsync_data;
        c.bus.write64(d, csr);
    }
    m!(c).kernel.vsync_flag = 0;
    m!(c).kernel.vsync_data = 0;
}

/// Set up the boot thread at `entry`: its registers, and its job (the entry's registered job
/// runs from the first poll). Without a job (a unit test driving guest code), `entry` runs
/// on the host stack from `c.pc`.
pub fn start_main_thread(c: &mut Cpu, entry: u32, argc: u32, argv: u32) {
    m!(c).kernel.boot_argc = argc;
    m!(c).kernel.boot_argv = argv;
    c.pc = entry;
    c.g[4][0] = sx(argc);
    c.g[5][0] = sx(argv);
    c.g[31][0] = sx(THREAD_EXIT);
    c.cop0[12] = 0x7001_0C01;
    c.cop0[15] = 0x2E20;
    m!(c).hw.vu0.vf[0][3] = 0x3F80_0000;
    m!(c).hw.vu1.vf[0][3] = 0x3F80_0000;
    if let Some(job) = thread_job(entry) {
        start_main_job(c, job);
    } else {
        // Guest code driven directly on the host stack (a unit test) runs as the boot thread.
        m!(c).kernel.current = 1;
    }
}

/// A syscall the native game no longer makes: halt with its name.
fn removed(c: &mut Cpu, n: u32, pc: u32) {
    let msg = format!(
        "{}({n:#04x}) from {pc:#010x}: the kernel's threads, semaphores, alarms and handler \
         registration are gone (docs/plans/single-loop.md)",
        syscall_name(n)
    );
    eprintln!("[kernel] {msg}");
    m!(c).kernel.halted = Some(msg);
    ret(c, -1);
    c.pc = IDLE | UNWIND;
}

pub fn syscall_name(n: u32) -> &'static str {
    match n {
        0x01 => "ResetEE",
        0x02 => "SetGsCrt",
        0x04 => "Exit",
        0x06 => "LoadExecPS2",
        0x07 => "ExecPS2",
        0x10 => "AddIntcHandler",
        0x11 => "RemoveIntcHandler",
        0x12 => "AddDmacHandler",
        0x13 => "RemoveDmacHandler",
        0x14 => "EnableIntc",
        0x15 => "DisableIntc",
        0x16 => "EnableDmac",
        0x17 => "DisableDmac",
        0x18 | 0xFC => "SetAlarm",
        0x19 | 0xFD => "ReleaseAlarm",
        0x1A => "iEnableIntc",
        0x1B => "iDisableIntc",
        0x1C => "iEnableDmac",
        0x1D => "iDisableDmac",
        0x1E | 0xFE => "iSetAlarm",
        0x1F | 0xFF => "iReleaseAlarm",
        0x20 => "CreateThread",
        0x21 => "DeleteThread",
        0x22 => "StartThread",
        0x23 => "ExitThread",
        0x24 => "ExitDeleteThread",
        0x25 => "TerminateThread",
        0x26 => "iTerminateThread",
        0x29 => "ChangeThreadPriority",
        0x2A => "iChangeThreadPriority",
        0x2B => "RotateThreadReadyQueue",
        0x2C => "iRotateThreadReadyQueue",
        0x2D => "ReleaseWaitThread",
        0x2E => "iReleaseWaitThread",
        0x2F => "GetThreadId",
        0x30 => "ReferThreadStatus",
        0x31 => "iReferThreadStatus",
        0x32 => "SleepThread",
        0x33 => "WakeupThread",
        0x34 => "iWakeupThread",
        0x35 => "CancelWakeupThread",
        0x36 => "iCancelWakeupThread",
        0x37 => "SuspendThread",
        0x38 => "iSuspendThread",
        0x39 => "ResumeThread",
        0x3A => "iResumeThread",
        0x3C => "InitMainThread",
        0x3D => "InitHeap",
        0x3E => "EndOfHeap",
        0x40 => "CreateSema",
        0x41 => "DeleteSema",
        0x42 => "SignalSema",
        0x43 => "iSignalSema",
        0x44 => "WaitSema",
        0x45 => "PollSema",
        0x46 => "iPollSema",
        0x47 => "ReferSemaStatus",
        0x48 => "iReferSemaStatus",
        0x4A => "SetOsdConfigParam",
        0x4B => "GetOsdConfigParam",
        0x4C => "GetGsHParam",
        0x4D => "GetGsVParam",
        0x4E => "SetGsHParam",
        0x4F => "SetGsVParam",
        0x55..=0x59 => "TLB",
        0x5A => "kernel-patch",
        0x5B => "GetEntryAddress",
        0x64 => "FlushCache",
        0x68 => "iFlushCache",
        0x6B => "SifStopDma",
        0x70 => "GsGetIMR",
        0x71 => "GsPutIMR",
        0x73 => "SetVSyncFlag",
        0x74 => "SetSyscall",
        0x76 => "SifDmaStat",
        0x77 => "SifSetDma",
        0x78 => "SifSetDChain",
        0x79 => "SifSetReg",
        0x7A => "SifGetReg",
        0x7C => "Deci2Call",
        0x7E => "MachineType",
        0x7F => "GetMemorySize",
        0x83 => "FindAddress",
        0x85 => "SetMemoryMode",
        _ => "?",
    }
}

/// Handle a `syscall` instruction at `pc`. On entry `c.pc` is `pc + 4`.
pub fn syscall(c: &mut Cpu, pc: u32) {
    let mut n = c.g[3][0] as u32;
    let interrupt_variant = n & 0x8000_0000 != 0;
    if interrupt_variant {
        n = 0u32.wrapping_sub(n);
    }
    *m!(c).kernel.syscall_counts.entry(n).or_default() += 1;
    if m!(c).kernel.trace_syscalls {
        eprintln!(
            "[sys] {}({n:#04x}) {:08x} {:08x} {:08x} {:08x} from {pc:#010x} job {} ra {:08x} cyc {}",
            syscall_name(n),
            arg(c, 0),
            arg(c, 1),
            arg(c, 2),
            arg(c, 3),
            crate::mr!(c).kernel.current,
            c.g[31][0] as u32,
            c.now()
        );
    }
    let raw = c.g[3][0] as u32;
    let call = Firmware::from_syscall(raw, [arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3)]);
    if let Some(call) = call {
        if let Some(v) = c.firmware(call) {
            ret(c, v);
        }
        return;
    }
    match n {
        0x01 => ret(c, 0),
        // Handlers, interrupt masks, alarms, threads, semaphores, SetSyscall.
        0x10..=0x1F | 0x20..=0x3A | 0x40..=0x48 | 0x74 | 0xFC..=0xFF => removed(c, n, pc),
        0x7E => ret(c, 0),
        0x85 => ret(c, 0),
        0x4C..=0x4F => ret(c, 0),
        _ => {
            eprintln!(
                "[sys] unhandled syscall {n:#04x} ({}) from {pc:#010x}",
                syscall_name(n)
            );
            ret(c, 0)
        }
    }
}

/// The hardware and firmware settings ([`Hooks::firmware`](ssx3_ee_rt::Hooks)): what the
/// game's libkernl stubs ask for, typed. `None` when the call stopped the machine.
pub fn firmware(c: &mut Cpu, call: Firmware) -> Option<i64> {
    Some(match call {
        Firmware::SetGsCrt {
            interlace,
            mode,
            field,
        } => {
            crate::machine::set_gs_crt(c, interlace, mode, field);
            0
        }
        Firmware::Exit { code } => {
            m!(c).kernel.halted = Some(format!("Exit({})", code as i32));
            c.pc = IDLE | UNWIND;
            return None;
        }
        Firmware::LoadExecPs2 { path } => {
            let path = c.bus.read_cstr(path);
            m!(c).kernel.halted = Some(format!("LoadExecPS2({path})"));
            c.pc = IDLE | UNWIND;
            return None;
        }
        // The boot thread's stack and its argc/argv block (argc, argv[16], strings).
        Firmware::InitMainThread {
            stack, size, args, ..
        } => {
            let top = if stack == 0xFFFF_FFFF {
                crate::bus::RAM_SIZE as u32 - 0x1000
            } else {
                stack + size
            };
            m!(c).kernel.main_stack = top - size;
            m!(c).kernel.main_stack_size = size;
            if args != 0 {
                let argc = m!(c).kernel.boot_argc.min(16);
                let mut payload = args + 4 + 16 * 4;
                for i in 0..argc {
                    let argv = m!(c).kernel.boot_argv;
                    let from = c.bus.read32(argv + 4 * i);
                    let s = c.bus.read_cstr(from);
                    c.bus.write32(args + 4 + 4 * i, payload);
                    let mut bytes = s.into_bytes();
                    bytes.push(0);
                    c.bus.write_bytes(payload, &bytes);
                    payload += bytes.len() as u32;
                }
                c.bus.write32(args, argc);
            }
            (top - CONTEXT_RESERVE) as i32 as i64
        }
        // The heap ends at the stack when the size is -1.
        Firmware::InitHeap { start, size } => {
            let heap = if size == 0xFFFF_FFFF {
                m!(c).kernel.main_stack
            } else {
                start + size
            };
            m!(c).kernel.heap = heap;
            heap as i32 as i64
        }
        Firmware::EndOfHeap => m!(c).kernel.heap as i32 as i64,
        Firmware::SetSyscall { index, .. } => {
            let msg = format!(
                "SetSyscall({index:#x}): the machine has no syscall table to patch \
                 (docs/plans/single-loop.md)"
            );
            eprintln!("[kernel] {msg}");
            m!(c).kernel.halted = Some(msg);
            c.pc = IDLE | UNWIND;
            return None;
        }
        Firmware::SetOsdConfigParam { param } => {
            let v = c.bus.read32(param);
            m!(c).kernel.osd_config = v;
            0
        }
        Firmware::GetOsdConfigParam { param } => {
            let v = m!(c).kernel.osd_config;
            c.bus.write32(param, v);
            0
        }
        // TLB setup and the kernel patching `_InitSys` does: accepted and ignored.
        Firmware::KernelPatch { .. }
        | Firmware::SifStopDma
        | Firmware::InitTlb
        | Firmware::ExecOsd { .. }
        | Firmware::GetOsdConfigParam2 { .. } => 0,
        Firmware::GsGetImr => m!(c).hw.gs.read_priv(0x1010) as i64,
        Firmware::GsPutImr { imr } => {
            let old = m!(c).hw.gs.read_priv(0x1010);
            m!(c).hw.gs.write_priv(0x1010, imr as u64);
            old as i64
        }
        Firmware::SetVSyncFlag { flag, data } => {
            m!(c).kernel.vsync_flag = flag;
            m!(c).kernel.vsync_data = data;
            0
        }
        Firmware::SifDmaStat { id } => crate::sif::dma_stat(c, id) as i64,
        Firmware::SifSetDma { transfers, count } => crate::sif::set_dma(c, transfers, count) as i64,
        Firmware::SifSetDChain { interrupt } => {
            if interrupt {
                crate::sif::packet_processed(c);
            }
            0
        }
        Firmware::SifSetReg { reg, value } => {
            crate::sif::set_reg(c, reg, value);
            0
        }
        Firmware::SifGetReg { reg } => crate::sif::get_reg(c, reg) as i32 as i64,
        Firmware::Deci2Call { function, .. } => {
            if (1..=6).contains(&function) {
                -1
            } else {
                0
            }
        }
        Firmware::MemorySize => crate::bus::RAM_SIZE as i64,
        // libkernl's _InitSys (0x42c1f0) looks up two kernel syscall-table entries and loops
        // until `found - 0x20c` (for 0x42c168) equals `found - 0x168` (for 0x42c130). Answer
        // consistently so both agree on a fake table base in otherwise unused kernel RAM.
        Firmware::FindAddress { value, .. } => {
            const BASE: u32 = 0x8003_0000;
            let off = match value {
                0x0042_c168 => 0x20c,
                0x0042_c130 => 0x168,
                _ => 0x100,
            };
            (BASE + off) as i32 as i64
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ssx3_ee_rt::exec::Executor;

    const ENTRY: u32 = 0x0000_7100;
    const APP: u32 = 0x0010_0000;
    const EXEC: u32 = 0x0011_0000;
    const HEAP_POINTER: u32 = 0x0012_0000;

    fn signal_frame(c: &mut Cpu, _cause: u32, _arg: u32) -> u32 {
        let app = c.bus.read32((c.g[28][0] as u32).wrapping_add(0x2a74));
        let exec = c.bus.read32(app + 8);
        if c.bus.read32(exec + 0x4038) == 0 {
            let count = c.bus.read32(exec + 0x18);
            c.bus.write32(exec + 0x18, count + 1);
        }
        c.g[28][0] = 0xdead_beef;
        0
    }

    #[test]
    fn removal_counts_only_handlers_on_the_same_line() {
        register_native_handler(ENTRY, signal_frame);
        for dmac in [false, true] {
            let mut c = crate::new_cpu();
            let first = add_handler_hook(&mut c, dmac, 2, ENTRY, 0);
            let second = add_handler_hook(&mut c, dmac, 2, ENTRY, 0);
            let other = add_handler_hook(&mut c, dmac, 3, ENTRY, 0);
            assert_eq!(remove_handler_hook(&mut c, !dmac, first), -1);
            assert_eq!(remove_handler_hook(&mut c, dmac, first), 1);
            assert_eq!(remove_handler_hook(&mut c, dmac, first), -1);
            assert_eq!(remove_handler_hook(&mut c, dmac, second), 0);
            assert_eq!(remove_handler_hook(&mut c, dmac, other), 0);
        }
    }

    #[test]
    fn registered_interrupts_keep_the_jobs_global_base_after_it_is_swapped_out() {
        register_native_handler(ENTRY, signal_frame);
        for gp in [0x004a_30f0, 0x004b_30f0] {
            for dmac in [false, true] {
                let mut c = crate::new_cpu();
                c.bus.write32(gp + 0x2a74, APP);
                c.bus.write32(APP + 8, EXEC);
                // With idle GP=0 the legacy lookup reads the heap pointer at RAM+8,
                // whose unrelated nonzero word suppresses the real frame signal.
                c.bus.write32(8, HEAP_POINTER);
                c.bus.write32(HEAP_POINTER + 0x4038, 1);
                let mut jobs = Executor::new();
                jobs.spawn(&mut c, 1, None, |mut cx| async move {
                    let c = cx.cpu();
                    c.g[28][0] = sx(gp);
                    assert!(add_handler_hook(c, dmac, 3, ENTRY, 0) > 0);
                });
                assert_eq!(c.g[28][0], 0, "the job's registers are swapped out");
                c.cop0[12] = 0x10001;
                irq_enable_hook(&mut c, dmac, 3, true);
                if dmac {
                    m!(&mut c).hw.d_stat |= 1 << 3;
                } else {
                    m!(&mut c).hw.i_stat |= 1 << 3;
                }
                service(&mut c);
                assert_eq!(c.bus.read32(EXEC + 0x18), 1, "gp {gp:#x}, dmac {dmac}");
                assert_eq!(c.g[28][0], 0, "restore the idle host, not the handler");
                assert_eq!(c.cop0[12], 0x10001);
                assert!(m!(&mut c).kernel.halted.is_none());
            }
        }
    }
}
