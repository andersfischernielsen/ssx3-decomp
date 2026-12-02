//! High-level emulation of the EE kernel (the PS2 BIOS syscall layer).
//!
//! The kernel is firmware, not game code, so it is provided natively. Design
//! and much of the behaviour are ported from ps2-web-recomp's
//! `runtime/src/kernel.cpp` (MIT, Copyright (c) 2026 Samir Nuri):
//!
//! * Threads are register contexts. A switch saves the live CPU state into the
//!   current thread, loads the next one, and sets [`UNWIND`] in `pc` so every
//!   generated frame returns to the trampoline, which then re-enters the
//!   recompiled code at the new thread's `pc`.
//! * Interrupt and alarm handlers run nested via [`run_guest`], on a kernel
//!   stack, returning through the magic address [`HANDLER_RETURN`].
//!
//! Syscall numbers follow this game's libkernel (see
//! `docs/investigation/boot-path.md`): SetAlarm/ReleaseAlarm are also reachable
//! as 0xFC/0xFD, and 0x79/0x7A are sceSifSetReg/GetReg.

use std::collections::{BTreeMap, VecDeque};

use crate::cpu::{sx, Cpu, UNWIND};

/// Fake return address for nested handler calls; never translated code.
pub const HANDLER_RETURN: u32 = 0x0000_1000;
/// Where the trampoline parks when no thread is runnable.
pub const IDLE: u32 = 0x0000_1010;
/// Return address given to new threads (falling off the entry = ExitThread).
pub const THREAD_EXIT: u32 = 0x0000_1020;
const KERNEL_STACK_TOP: u32 = 0x0008_0000;
const SYSCALL_TABLE: u32 = 0x0000_1800;
const CONTEXT_RESERVE: u32 = 0x2A0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Run = 1,
    Ready = 2,
    Wait = 4,
    Dormant = 16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaitType {
    None,
    Sleep,
    Sema,
}

/// Saved register state of a thread.
#[derive(Clone, Copy)]
pub struct Context {
    pub g: [[u64; 2]; 32],
    pub hi: [u64; 2],
    pub lo: [u64; 2],
    pub sa: u32,
    pub f: [u32; 32],
    pub facc: u32,
    pub fcr31: u32,
    pub pc: u32,
}

impl Default for Context {
    fn default() -> Self {
        Self {
            g: [[0; 2]; 32],
            hi: [0; 2],
            lo: [0; 2],
            sa: 0,
            f: [0; 32],
            facc: 0,
            fcr31: 0,
            pc: 0,
        }
    }
}

#[derive(Clone)]
pub struct Thread {
    pub id: i32,
    pub status: Status,
    pub priority: i32,
    pub init_priority: i32,
    pub entry: u32,
    pub stack: u32,
    pub stack_size: u32,
    pub gp: u32,
    pub heap: u32,
    pub option: u32,
    pub attr: u32,
    pub wakeups: i32,
    pub wait: WaitType,
    pub wait_id: i32,
    pub ctx: Context,
}

#[derive(Clone, Default)]
pub struct Sema {
    pub count: i32,
    pub max: i32,
    pub init: i32,
    pub attr: u32,
    pub option: u32,
    pub waiters: VecDeque<i32>,
}

#[derive(Clone, Copy)]
pub struct Handler {
    pub id: i32,
    pub cause: u32,
    pub address: u32,
    pub arg: u32,
    pub gp: u32,
}

#[derive(Clone, Copy)]
pub struct Alarm {
    pub callback: u32,
    pub arg: u32,
    pub gp: u32,
    pub due: u64,
}

pub struct Kernel {
    pub threads: BTreeMap<i32, Thread>,
    pub semas: BTreeMap<i32, Sema>,
    pub intc_handlers: Vec<Handler>,
    pub dmac_handlers: Vec<Handler>,
    pub alarms: BTreeMap<i32, Alarm>,
    pub current: i32,
    next_handler: i32,
    /// The last id [`start_job_hook`] handed out.
    pub next_job: i32,
    pub in_handler: bool,
    pub reschedule: bool,
    pub vsync_flag: u32,
    pub vsync_data: u32,
    osd_config: u32,
    pub boot_argc: u32,
    pub boot_argv: u32,
    pub trace_syscalls: bool,
    pub trace_threads: bool,
    pub halted: Option<String>,
    pub syscall_counts: BTreeMap<u32, u64>,
    /// Cycles consumed per thread (profiling).
    pub thread_cycles: BTreeMap<i32, u64>,
    pub last_switch: u64,
    /// Signals so far (`SignalSema`, `iSignalSema`): the jobs are polled again while there are new ones.
    pub signals: u64,
    /// Sound driver replies (`opt`, `kind`) waiting for interrupts to be enabled: the user
    /// command 1 handler runs on them (see `snd_native::reply`).
    pub user_cmds: std::collections::VecDeque<(u32, u32)>,
}

impl Default for Kernel {
    fn default() -> Self {
        Self::new()
    }
}

fn lowest_free<V>(m: &BTreeMap<i32, V>, limit: i32) -> i32 {
    (1..limit).find(|id| !m.contains_key(id)).unwrap_or(-1)
}

impl Kernel {
    pub fn new() -> Self {
        Self {
            threads: BTreeMap::new(),
            semas: BTreeMap::new(),
            intc_handlers: Vec::new(),
            dmac_handlers: Vec::new(),
            current: 0,
            next_handler: 1,
            next_job: 0,
            in_handler: false,
            reschedule: false,
            vsync_flag: 0,
            vsync_data: 0,
            osd_config: 0,
            boot_argc: 0,
            boot_argv: 0,
            trace_syscalls: ssx3_core::config::var("SSX3_TRACE_SYSCALLS").is_some(),
            trace_threads: ssx3_core::config::var("SSX3_TRACE_THREADS").is_some(),
            halted: None,
            syscall_counts: BTreeMap::new(),
            thread_cycles: BTreeMap::new(),
            last_switch: 0,
            signals: 0,
            user_cmds: std::collections::VecDeque::new(),
            alarms: BTreeMap::new(),
        }
    }

    fn cur(&mut self) -> Option<&mut Thread> {
        let id = self.current;
        self.threads.get_mut(&id)
    }

    fn thread_id(&self, id: i32) -> i32 {
        if id == 0 {
            self.current
        } else {
            id
        }
    }

    fn make_ready(&mut self, id: i32) {
        if let Some(t) = self.threads.get_mut(&id) {
            t.status = Status::Ready;
        }
        self.reschedule = true;
    }

    /// The thread to run next: none. Every thread is a job that the frame driver polls; the
    /// kernel schedules nothing (a job that blocks or is preempted halts in `switch_to`).
    fn best_ready(&self) -> Option<i32> {
        None
    }

    fn release(&mut self, id: i32, result: i64) {
        if let Some(t) = self.threads.get_mut(&id) {
            t.wait = WaitType::None;
            t.ctx.g[2][0] = result as u64;
        }
        self.make_ready(id);
    }
}

static INERT_ENTRIES: std::sync::Mutex<Vec<u32>> = std::sync::Mutex::new(Vec::new());

/// Threads created at `entry` are never run: `StartThread` succeeds and the
/// thread stays dormant. For threads that only park on a semaphore nobody
/// serves any more (their library is native).
pub fn register_inert_entry(entry: u32) {
    let mut v = INERT_ENTRIES.lock().unwrap();
    if !v.contains(&entry) {
        v.push(entry);
    }
}

fn inert_entry(entry: u32) -> bool {
    INERT_ENTRIES.lock().unwrap().contains(&entry)
}

/// A handler written in Rust: the machine, the interrupt cause and the argument it was
/// installed with; the guest's `v0`.
pub type NativeHandler = fn(&mut Cpu, u32, u32) -> u32;

static NATIVE_HANDLERS: std::sync::Mutex<Vec<(u32, NativeHandler)>> =
    std::sync::Mutex::new(Vec::new());

/// Handlers installed with the entry address `entry` (`AddIntcHandler`, `AddDmacHandler`) run
/// as `handler` instead of as guest code.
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

/// Threads created at `entry` run as the async job `job` (from their `StartThread`).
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

/// Start the main thread's code as a job: the entry of thread 1 (`job` is
/// registered for it) runs from the next poll, with the registers `boot` set.
pub fn start_main_job(c: &mut Cpu, job: JobFn) {
    let mut jobs = std::mem::take(&mut m!(c).jobs);
    jobs.spawn_idle(c, 1, None, job);
    jobs.absorb(&mut m!(c).jobs);
    m!(c).jobs = jobs;
}

/// `Hooks::add_handler`: route `cause` (a DMAC channel when `dmac`) to the native handler of
/// `entry`; its id.
pub fn add_handler_hook(c: &mut Cpu, dmac: bool, cause: u32, entry: u32, arg: u32) -> i32 {
    if native_handler(entry).is_none() {
        let msg = format!("handler {entry:#010x} for cause {cause} has no native version");
        let pc = c.pc;
        crate::machine::fatal(c, pc, &msg);
        return -1;
    }
    let k = &mut m!(c).kernel;
    let h = Handler {
        id: k.next_handler,
        cause,
        address: entry,
        arg,
        gp: 0,
    };
    k.next_handler += 1;
    if dmac {
        k.dmac_handlers.push(h);
    } else {
        k.intc_handlers.push(h);
    }
    h.id
}

/// `Hooks::remove_handler`.
pub fn remove_handler_hook(c: &mut Cpu, dmac: bool, id: i32) {
    let k = &mut m!(c).kernel;
    let list = if dmac {
        &mut k.dmac_handlers
    } else {
        &mut k.intc_handlers
    };
    list.retain(|h| h.id != id);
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

/// Job ids handed out by [`start_job_hook`] (above the kernel's thread ids).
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
    let host = save_context(c);
    c.g[4][0] = sx(arg);
    c.g[28][0] = sx(gp);
    c.g[29][0] = sx(sp);
    c.g[31][0] = sx(THREAD_EXIT);
    c.pc = entry;
    let mut jobs = std::mem::take(&mut m!(c).jobs);
    jobs.spawn_idle(c, id, None, job);
    jobs.absorb(&mut m!(c).jobs);
    m!(c).jobs = jobs;
    load_context(c, &host);
    id
}

/// `Hooks::thread_id`: `GetThreadId`.
pub fn thread_id_hook(c: &mut Cpu) -> u32 {
    m!(c).kernel.current as u32
}

/// `Hooks::poll_sema`: take a count of semaphore `id` if there is one.
pub fn poll_sema_hook(c: &mut Cpu, id: i32) -> bool {
    match m!(c).kernel.semas.get_mut(&id) {
        Some(s) if s.count > 0 => {
            s.count -= 1;
            true
        }
        _ => false,
    }
}

/// Poll the jobs, each as the thread that owns it (current and Running while
/// it is polled, Dormant between polls: nothing schedules a job's thread).
fn poll_jobs(c: &mut Cpu) {
    if m!(c).jobs.pending() == 0 {
        return;
    }
    let mut jobs = std::mem::take(&mut m!(c).jobs);
    let cur = m!(c).kernel.current;
    let frame = m!(c).sched.frames;
    jobs.poll_at(c, frame, &mut |c, tid, entering| {
        if entering {
            m!(c).kernel.current = tid;
            if let Some(t) = m!(c).kernel.threads.get_mut(&tid) {
                t.status = Status::Run;
            }
        } else {
            if let Some(t) = m!(c).kernel.threads.get_mut(&tid) {
                if t.status == Status::Run {
                    t.status = Status::Dormant;
                }
            }
            m!(c).kernel.current = cur;
        }
    });
    jobs.absorb(&mut m!(c).jobs);
    m!(c).jobs = jobs;
}

/// Poll the jobs until a round starts no more work (a signal of a semaphore may wake
/// a job that is polled earlier in the round, so go round again while there were signals).
pub fn run_steps(c: &mut Cpu) {
    loop {
        let before = (m!(c).kernel.signals, c.state.wakes);
        poll_jobs(c);
        if m!(c).kernel.halted.is_some() || (m!(c).kernel.signals, c.state.wakes) == before {
            return;
        }
    }
}

pub fn save_context(c: &Cpu) -> Context {
    Context {
        g: c.g,
        hi: c.hi,
        lo: c.lo,
        sa: c.sa,
        f: c.f,
        facc: c.facc,
        fcr31: c.fcr31,
        pc: c.pc & !UNWIND,
    }
}

pub fn load_context(c: &mut Cpu, x: &Context) {
    c.g = x.g;
    c.hi = x.hi;
    c.lo = x.lo;
    c.sa = x.sa;
    c.f = x.f;
    c.facc = x.facc;
    c.fcr31 = x.fcr31;
    c.pc = x.pc;
}

fn arg(c: &Cpu, i: usize) -> u32 {
    c.g[4 + i][0] as u32
}

fn ret(c: &mut Cpu, v: i64) {
    c.g[2][0] = v as u64;
}

fn switch_to(c: &mut Cpu, next: Option<i32>) {
    let cur = m!(c).kernel.current;
    if Some(cur) == next {
        return;
    }
    let spent = c.cycles - m!(c).kernel.last_switch;
    *m!(c).kernel.thread_cycles.entry(cur).or_default() += spent;
    m!(c).kernel.last_switch = c.cycles;
    let ctx = save_context(c);
    let cur_ra = ctx.g[31][0] as u32;
    let mut preempted = false;
    if let Some(t) = m!(c).kernel.threads.get_mut(&cur) {
        if t.status != Status::Dormant {
            t.ctx = ctx;
            if t.status == Status::Run {
                t.status = Status::Ready;
                preempted = true;
            }
        }
    }
    match next {
        Some(id) => {
            let t = m!(c).kernel.threads.get_mut(&id).unwrap();
            t.status = Status::Run;
            let ctx = t.ctx;
            m!(c).kernel.current = id;
            load_context(c, &ctx);
            if m!(c).kernel.trace_threads {
                eprintln!(
                    "[thread] {cur} -> {id} at {:#010x} cyc {}",
                    ctx.pc, c.cycles
                );
            }
        }
        None => {
            m!(c).kernel.current = 0;
            c.pc = IDLE;
            if m!(c).kernel.trace_threads {
                eprintln!("[thread] {cur} -> idle cyc {}", c.cycles);
            }
        }
    }
    if cur != 0 {
        let exited = m!(c)
            .kernel
            .threads
            .get(&cur)
            .is_none_or(|t| t.status == Status::Dormant);
        if !preempted && exited {
            // A task's pass ended at its own wait: unwind out of its body to
            // `run_task`.
            c.pc |= UNWIND;
            return;
        }
        // A job or a pass that blocks or is preempted in the middle: its frames would
        // have to stay on the host stack, which one loop does not do.
        let what = if preempted { "was preempted" } else { "waits" };
        let msg = format!(
            "thread {cur} {what} at ra {cur_ra:#010x} (docs/plans/single-loop.md); stack:{}",
            stack_walk(c)
        );
        eprintln!("[kernel] {msg}");
        m!(c).kernel.halted = Some(msg);
        c.pc |= UNWIND;
    }
}

/// Likely return addresses on the running thread's stack (a word after a `jal` or
/// `jalr`), innermost first: where a wait came from.
fn stack_walk(c: &mut Cpu) -> String {
    let sp = c.g[29][0] as u32;
    let mut chain = String::new();
    for i in 0..0x3000u32 / 4 {
        let w = c.bus.read32(sp.wrapping_add(i * 4));
        if (0x0010_0000..0x0050_0000).contains(&w) && w % 4 == 0 {
            let op = c.bus.read32(w.wrapping_sub(8));
            if op >> 26 == 3 {
                chain += &format!(" {w:#x}->{:#x}", (op & 0x03ff_ffff) << 2);
            } else if op >> 26 == 0 && op & 0x3f == 9 {
                chain += &format!(" {w:#x}->jalr");
            }
        }
    }
    chain
}

pub fn reschedule(c: &mut Cpu) {
    m!(c).kernel.reschedule = false;
    if m!(c).kernel.in_handler {
        return;
    }
    let cur = m!(c).kernel.current;
    let running = m!(c)
        .kernel
        .threads
        .get(&cur)
        .is_some_and(|t| t.status == Status::Run);
    // Cooperative: in the booted game a running thread keeps the machine until it
    // blocks, sleeps or exits (nothing preempts it, nothing nests on its stack).
    if running {
        return;
    }
    let best = m!(c).kernel.best_ready();
    if best == Some(cur) && running {
        return;
    }
    switch_to(c, best);
}

fn block_current(c: &mut Cpu, w: WaitType, id: i32) {
    let ctx = save_context(c);
    if let Some(t) = m!(c).kernel.cur() {
        t.status = Status::Wait;
        t.wait = w;
        t.wait_id = id;
        t.ctx = ctx;
    }
    reschedule(c);
}

/// Run guest code at `address` to completion as a nested call (interrupt and
/// alarm handlers, custom syscalls). Returns `$v0`.
pub fn run_handler(c: &mut Cpu, address: u32, cause: u32, arg: u32, gp: u32) -> u32 {
    let Some(native) = native_handler(address) else {
        return run_guest(c, address, [cause, arg, 0, 0], gp);
    };
    let saved = save_context(c);
    let saved_depth = c.depth;
    let nested = m!(c).kernel.in_handler;
    m!(c).kernel.in_handler = true;
    let status = c.cop0[12];
    c.cop0[12] = (status & !0x10001) | 2;
    if gp != 0 {
        c.g[28][0] = sx(gp);
    }
    c.g[29][0] = sx(KERNEL_STACK_TOP - if nested { 0x4000 } else { 0 });
    c.g[31][0] = sx(HANDLER_RETURN);
    c.depth = 0;
    let result = native(c, cause, arg);
    load_context(c, &saved);
    c.depth = saved_depth;
    c.cop0[12] = status;
    m!(c).kernel.in_handler = nested;
    result
}

pub fn run_guest(c: &mut Cpu, address: u32, a: [u32; 4], gp: u32) -> u32 {
    let saved = save_context(c);
    let saved_depth = c.depth;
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
    load_context(c, &saved);
    c.depth = saved_depth;
    c.cop0[12] = status;
    m!(c).kernel.in_handler = nested;
    result
}

fn add_handler(c: &mut Cpu, dmac: bool) {
    let h = Handler {
        id: m!(c).kernel.next_handler,
        cause: arg(c, 0),
        address: arg(c, 1),
        arg: arg(c, 3),
        gp: c.g[28][0] as u32,
    };
    m!(c).kernel.next_handler += 1;
    let next = arg(c, 2) as i32;
    let list = if dmac {
        &mut m!(c).kernel.dmac_handlers
    } else {
        &mut m!(c).kernel.intc_handlers
    };
    if next == 0 {
        list.insert(0, h);
    } else if next == -1 {
        list.push(h);
    } else {
        let pos = list.iter().position(|x| x.id == next).unwrap_or(list.len());
        list.insert(pos, h);
    }
    ret(c, h.id as i64);
}

fn remove_handler(c: &mut Cpu, dmac: bool) {
    let id = arg(c, 1) as i32;
    let list = if dmac {
        &mut m!(c).kernel.dmac_handlers
    } else {
        &mut m!(c).kernel.intc_handlers
    };
    list.retain(|h| h.id != id);
    ret(c, 0);
}

pub fn interrupts_enabled(c: &Cpu) -> bool {
    let s = c.cop0[12];
    (s & 0x10001) == 0x10001 && s & 6 == 0
}

/// Deliver pending interrupts, then reschedule if needed. Called
/// from [`crate::machine::service_events`] outside handlers.
pub fn service(c: &mut Cpu) {
    if m!(c).kernel.in_handler {
        return;
    }
    run_alarms(c);
    if interrupts_enabled(c) {
        while let Some((opt, kind)) = m!(c).kernel.user_cmds.pop_front() {
            run_handler(c, crate::snd_native::USER_CMD1_HANDLER, opt, kind, 0);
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
                    if (run_handler(c, h.address, chn, h.arg, h.gp) as i32) < 0 {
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
                    if (run_handler(c, h.address, cause, h.arg, h.gp) as i32) < 0 {
                        break;
                    }
                }
            }
        }
    }
    crate::kick::service(c);
    if m!(c).kernel.reschedule || (c.pc & !UNWIND) == IDLE {
        reschedule(c);
    }
}

fn run_alarms(c: &mut Cpu) {
    loop {
        let now = c.cycles;
        let due = m!(c)
            .kernel
            .alarms
            .iter()
            .find(|(_, a)| a.due <= now)
            .map(|(id, a)| (*id, *a));
        let Some((id, a)) = due else { break };
        m!(c).kernel.alarms.remove(&id);
        let hsync = (now / crate::machine::HSYNC_CYCLES) as u32;
        run_guest(c, a.callback, [id as u32, hsync, a.arg, 0], a.gp);
        m!(c).kernel.reschedule = true;
    }
}

/// Earliest pending alarm deadline (for the event scheduler).
pub fn next_alarm(c: &Cpu) -> Option<u64> {
    mr!(c).kernel.alarms.values().map(|a| a.due).min()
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

/// Create the boot thread (id 1) running at `entry`.
pub fn start_main_thread(c: &mut Cpu, entry: u32, argc: u32, argv: u32) {
    m!(c).kernel.boot_argc = argc;
    m!(c).kernel.boot_argv = argv;
    let t = Thread {
        id: 1,
        status: Status::Run,
        priority: 0,
        init_priority: 0,
        entry,
        stack: 0,
        stack_size: 0,
        gp: 0,
        heap: 0,
        option: 0,
        attr: 0,
        wakeups: 0,
        wait: WaitType::None,
        wait_id: 0,
        ctx: Context::default(),
    };
    m!(c).kernel.threads.insert(1, t);
    m!(c).kernel.current = 1;
    c.pc = entry;
    c.g[4][0] = sx(argc);
    c.g[5][0] = sx(argv);
    c.g[31][0] = sx(THREAD_EXIT);
    c.cop0[12] = 0x7001_0C01;
    c.cop0[15] = 0x2E20;
    m!(c).hw.vu0.vf[0][3] = 0x3F80_0000;
    m!(c).hw.vu1.vf[0][3] = 0x3F80_0000;
    // Main is a job when one is registered for its entry: it runs from the first poll.
    if let Some(job) = thread_job(entry) {
        start_main_job(c, job);
        // Nothing runs between polls: the job is the current thread only while polled.
        m!(c).kernel.current = 0;
    }
}

/// `Hooks::signal_sema`: `iSignalSema` for native code, from a handler.
pub fn signal_sema_hook(c: &mut Cpu, id: i32) {
    signal_sema(c, id, true);
}

fn signal_sema(c: &mut Cpu, id: i32, interrupt: bool) {
    m!(c).kernel.signals += 1;
    let Some(s) = m!(c).kernel.semas.get_mut(&id) else {
        ret(c, -1);
        return;
    };
    let waiter = s.waiters.pop_front();
    if waiter.is_none() {
        s.count += 1;
    }
    ret(c, id as i64);
    if let Some(w) = waiter {
        m!(c).kernel.release(w, id as i64);
    }
    if !interrupt && waiter.is_some() {
        reschedule(c);
    }
}

fn wait_sema(c: &mut Cpu, id: i32) {
    let in_handler = m!(c).kernel.in_handler;
    let cur = m!(c).kernel.current;
    let Some(s) = m!(c).kernel.semas.get_mut(&id) else {
        ret(c, -1);
        return;
    };
    if s.count > 0 {
        s.count -= 1;
        ret(c, id as i64);
        return;
    }
    if in_handler {
        eprintln!("[kernel] WaitSema({id}) inside an interrupt handler");
        ret(c, id as i64);
        return;
    }
    s.waiters.push_back(cur);
    let (max, init) = (s.max, s.init);
    ret(c, id as i64);
    if m!(c).kernel.trace_syscalls {
        eprintln!(
            "[block] thread {cur} sema {id} ra {:08x} cyc {} (max {max} init {init})",
            c.g[31][0] as u32, c.cycles
        );
    }
    block_current(c, WaitType::Sema, id);
}

fn create_thread(c: &mut Cpu) -> i32 {
    let p = arg(c, 0);
    let id = lowest_free(&m!(c).kernel.threads, 256);
    if id < 0 {
        return -1;
    }
    let heap = m!(c).kernel.cur().map(|t| t.heap).unwrap_or(0);
    let rd = |c: &mut Cpu, o: u32| c.bus.read32(p + o);
    let t = Thread {
        id,
        status: Status::Dormant,
        entry: rd(c, 4),
        stack: rd(c, 8),
        stack_size: rd(c, 12),
        gp: rd(c, 16),
        priority: rd(c, 20) as i32,
        init_priority: rd(c, 20) as i32,
        attr: rd(c, 28),
        option: rd(c, 32),
        heap,
        wakeups: 0,
        wait: WaitType::None,
        wait_id: 0,
        ctx: Context::default(),
    };
    if m!(c).kernel.trace_threads {
        eprintln!(
            "[thread] create {id} entry {:#010x} stack {:#010x}+{:#x} prio {}",
            t.entry, t.stack, t.stack_size, t.priority
        );
    }
    m!(c).kernel.threads.insert(id, t);
    id
}

fn exit_current(c: &mut Cpu, remove: bool) {
    let id = m!(c).kernel.current;
    if let Some(t) = m!(c).kernel.threads.get_mut(&id) {
        t.status = Status::Dormant;
    }
    if remove {
        m!(c).kernel.threads.remove(&id);
        m!(c).kernel.current = 0;
    }
    reschedule(c);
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
            "[sys] {}({n:#04x}) {:08x} {:08x} {:08x} {:08x} from {pc:#010x} thread {} ra {:08x} cyc {}",
            syscall_name(n),
            arg(c, 0),
            arg(c, 1),
            arg(c, 2),
            arg(c, 3),
            m!(c).kernel.current,
            c.g[31][0] as u32,
            c.cycles
        );
    }
    // Syscalls redirected with SetSyscall to translated game code.
    if n < 0x100 && !matches!(n, 0x5A | 0x74 | 0x83) {
        let custom = c.bus.ram_u32(SYSCALL_TABLE + n * 4);
        if custom != 0 && crate::machine::has_code(custom & 0x1FFF_FFFF) {
            let a = [arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3)];
            let gp = c.g[28][0] as u32;
            let r = run_guest(c, custom & 0x1FFF_FFFF, a, gp);
            ret(c, r as i32 as i64);
            return;
        }
    }
    match n {
        0x01 => ret(c, 0),
        0x02 => {
            crate::machine::set_gs_crt(c, arg(c, 0), arg(c, 1), arg(c, 2));
            ret(c, 0)
        }
        0x04 => {
            let a0 = arg(c, 0);
            m!(c).kernel.halted = Some(format!("Exit({})", a0 as i32));
            c.pc = IDLE | UNWIND;
        }
        0x06 | 0x07 => {
            let path = c.bus.read_cstr(arg(c, 0));
            m!(c).kernel.halted = Some(format!("LoadExecPS2({path})"));
            c.pc = IDLE | UNWIND;
        }
        0x10 => add_handler(c, false),
        0x11 => remove_handler(c, false),
        0x12 => add_handler(c, true),
        0x13 => remove_handler(c, true),
        0x14 | 0x1A | 0x15 | 0x1B => {
            let bit = 1u32 << (arg(c, 0) & 31);
            let enable = n == 0x14 || n == 0x1A;
            let was = m!(c).hw.i_mask & bit != 0;
            if enable {
                m!(c).hw.i_mask |= bit;
            } else {
                m!(c).hw.i_mask &= !bit;
            }
            m!(c).hw.irq_dirty = true;
            ret(c, (was != enable) as i64)
        }
        0x16 | 0x1C | 0x17 | 0x1D => {
            let bit = 1u32 << (16 + (arg(c, 0) & 15));
            let enable = n == 0x16 || n == 0x1C;
            let was = m!(c).hw.d_stat & bit != 0;
            if enable {
                m!(c).hw.d_stat |= bit;
            } else {
                m!(c).hw.d_stat &= !bit;
            }
            m!(c).hw.irq_dirty = true;
            ret(c, (was != enable) as i64)
        }
        0x18 | 0x1E | 0xFC | 0xFE => {
            let id = lowest_free(&m!(c).kernel.alarms, 64);
            if id < 0 {
                ret(c, -1);
            } else {
                let due = c.cycles + (arg(c, 0) & 0xFFFF) as u64 * crate::machine::HSYNC_CYCLES;
                let a = Alarm {
                    callback: arg(c, 1),
                    arg: arg(c, 2),
                    gp: c.g[28][0] as u32,
                    due,
                };
                m!(c).kernel.alarms.insert(id, a);
                c.next_event = c.next_event.min(due);
                ret(c, id as i64);
            }
        }
        0x20 => {
            let id = create_thread(c);
            ret(c, id as i64)
        }
        // The thread, semaphore and alarm calls the game never makes (checked over the replay, the nine events and
        // the eight scenarios): halt with a message instead of emulating it.
        0x19
        | 0x1F
        | 0xFD
        | 0xFF
        | 0x47
        | 0x48
        | 0x21
        | 0x25
        | 0x26
        | 0x2A
        | 0x2C
        | 0x2D
        | 0x2E
        | 0x31
        | 0x33
        | 0x35..=0x3A => {
            let msg = format!(
                "{}({n:#04x}) from {pc:#010x}: not supported, the game does not call it (docs/plans/single-loop.md)",
                syscall_name(n)
            );
            eprintln!("[kernel] {msg}");
            m!(c).kernel.halted = Some(msg);
            ret(c, -1);
        }
        0x22 => {
            let a0 = arg(c, 0);
            let id = m!(c).kernel.thread_id(a0 as i32);
            let a1 = arg(c, 1);
            let Some(t) = m!(c).kernel.threads.get_mut(&id) else {
                ret(c, -1);
                return;
            };
            let entry = t.entry;
            if inert_entry(entry) {
                ret(c, id as i64);
                return;
            }
            if let Some(job) = thread_job(entry) {
                let (gp, sp) = {
                    let t = &m!(c).kernel.threads[&id];
                    (t.gp, t.stack + t.stack_size - CONTEXT_RESERVE)
                };
                // The job's registers: the thread's own gp and stack, `a1` its argument.
                let host = save_context(c);
                c.g[4][0] = sx(a1);
                c.g[28][0] = sx(gp);
                c.g[29][0] = sx(sp);
                c.g[31][0] = sx(THREAD_EXIT);
                c.pc = entry;
                let mut jobs = std::mem::take(&mut m!(c).jobs);
                jobs.spawn_idle(c, id, None, job);
                jobs.absorb(&mut m!(c).jobs);
                m!(c).jobs = jobs;
                load_context(c, &host);
                ret(c, id as i64);
                return;
            }
            // Main is the only guest thread (it is not started by this call).
            let msg = format!(
                "StartThread of entry {entry:#010x}: guest threads are not supported; make it a job or an inert entry (docs/plans/single-loop.md)"
            );
            eprintln!("[kernel] {msg}");
            m!(c).kernel.halted = Some(msg);
            ret(c, -1);
        }
        0x23 => exit_current(c, false),
        0x24 => exit_current(c, true),
        0x29 => {
            let a0 = arg(c, 0);
            let id = m!(c).kernel.thread_id(a0 as i32);
            let prio = (arg(c, 1) as i32) & 127;
            let Some(t) = m!(c).kernel.threads.get_mut(&id) else {
                ret(c, -1);
                return;
            };
            let old = t.priority;
            t.priority = prio;
            ret(c, old as i64);
            reschedule(c);
        }
        0x2B => {
            let prio = (arg(c, 0) as i32) & 127;
            // A yield: nothing else is ready to take the machine.
            ret(c, prio as i64);
            reschedule(c);
        }
        0x2F => {
            let id = m!(c).kernel.current;
            ret(c, id as i64)
        }
        0x30 => {
            let a0 = arg(c, 0);
            let id = m!(c).kernel.thread_id(a0 as i32);
            let p = arg(c, 1);
            let Some(t) = m!(c).kernel.threads.get(&id).cloned() else {
                ret(c, -1);
                return;
            };
            if p != 0 {
                let words = [
                    t.status as u32,
                    t.entry,
                    t.stack,
                    t.stack_size,
                    t.gp,
                    t.init_priority as u32,
                    t.priority as u32,
                    t.attr,
                    t.option,
                    match t.wait {
                        WaitType::Sema => 2,
                        WaitType::Sleep => 1,
                        WaitType::None => 0,
                    },
                    t.wait_id as u32,
                    t.wakeups as u32,
                ];
                for (i, w) in words.iter().enumerate() {
                    c.bus.write32(p + i as u32 * 4, *w);
                }
            }
            ret(c, t.status as i64)
        }
        0x32 => {
            let id = m!(c).kernel.current;
            ret(c, id as i64);
            let t = m!(c).kernel.threads.get_mut(&id).unwrap();
            if t.wakeups > 0 {
                t.wakeups -= 1;
            } else {
                block_current(c, WaitType::Sleep, 0);
            }
        }
        0x34 => {
            let a0 = arg(c, 0);
            let id = m!(c).kernel.thread_id(a0 as i32);
            let Some(t) = m!(c).kernel.threads.get_mut(&id) else {
                ret(c, -1);
                return;
            };
            if t.wait == WaitType::Sleep {
                m!(c).kernel.release(id, id as i64);
            } else {
                t.wakeups += 1;
            }
            ret(c, id as i64);
        }
        0x3C => {
            let (gp, stack, size, args) = (arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
            let top = if stack == 0xFFFF_FFFF {
                crate::bus::RAM_SIZE as u32 - 0x1000
            } else {
                stack + size
            };
            if let Some(t) = m!(c).kernel.cur() {
                t.stack = top - size;
                t.stack_size = size;
                t.gp = gp;
            }
            if args != 0 {
                // argc/argv block: argc, argv[16], strings.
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
            ret(c, (top - CONTEXT_RESERVE) as i32 as i64)
        }
        0x3D => {
            let (start, size) = (arg(c, 0), arg(c, 1));
            let heap = if size == 0xFFFF_FFFF {
                m!(c).kernel.cur().map(|t| t.stack).unwrap_or(0)
            } else {
                start + size
            };
            if let Some(t) = m!(c).kernel.cur() {
                t.heap = heap;
            }
            ret(c, heap as i32 as i64)
        }
        0x3E => {
            let h = m!(c).kernel.cur().map(|t| t.heap).unwrap_or(0);
            ret(c, h as i32 as i64)
        }
        0x40 => {
            let p = arg(c, 0);
            let s = Sema {
                count: c.bus.read32(p + 8) as i32,
                max: c.bus.read32(p + 4) as i32,
                init: c.bus.read32(p + 8) as i32,
                attr: c.bus.read32(p + 16),
                option: c.bus.read32(p + 20),
                waiters: VecDeque::new(),
            };
            let id = lowest_free(&m!(c).kernel.semas, 256);
            if id > 0 {
                m!(c).kernel.semas.insert(id, s);
            }
            ret(c, id as i64)
        }
        0x41 => {
            let id = arg(c, 0) as i32;
            let Some(s) = m!(c).kernel.semas.remove(&id) else {
                ret(c, -1);
                return;
            };
            for w in s.waiters {
                m!(c).kernel.release(w, -425);
            }
            ret(c, id as i64);
            reschedule(c);
        }
        0x42 => {
            if crate::frame_verify::enabled() {
                crate::frame_verify::on_signal_sema(c, arg(c, 0) as i32);
            }
            if crate::frame_sink::enabled() {
                crate::frame_sink::on_signal_sema(c, arg(c, 0) as i32);
            }
            if crate::kick::on_signal(c, arg(c, 0) as i32, false) {
                return ret(c, arg(c, 0) as i64);
            }
            signal_sema(c, arg(c, 0) as i32, false)
        }
        0x43 => {
            if crate::kick::on_signal(c, arg(c, 0) as i32, true) {
                return ret(c, arg(c, 0) as i64);
            }
            signal_sema(c, arg(c, 0) as i32, true)
        }
        0x44 => wait_sema(c, arg(c, 0) as i32),
        0x45 | 0x46 => {
            let id = arg(c, 0) as i32;
            match m!(c).kernel.semas.get_mut(&id) {
                Some(s) if s.count > 0 => {
                    s.count -= 1;
                    ret(c, id as i64)
                }
                _ => ret(c, -1),
            }
        }
        0x4A => {
            let v = c.bus.read32(arg(c, 0));
            m!(c).kernel.osd_config = v;
            ret(c, 0)
        }
        0x4B => {
            let v = m!(c).kernel.osd_config;
            c.bus.write32(arg(c, 0), v);
            ret(c, 0)
        }
        // TLB setup and kernel patching done by _InitSys: accept and ignore.
        0x55..=0x5A | 0x5B | 0x64 | 0x68 | 0x6B => ret(c, 0),
        0x70 => {
            let v = m!(c).hw.gs.read_priv(0x1010);
            ret(c, v as i64)
        }
        0x71 => {
            let old = m!(c).hw.gs.read_priv(0x1010);
            let a0 = arg(c, 0);
            m!(c).hw.gs.write_priv(0x1010, a0 as u64);
            ret(c, old as i64)
        }
        0x73 => {
            let a0 = arg(c, 0);
            m!(c).kernel.vsync_flag = a0;
            let a1 = arg(c, 1);
            m!(c).kernel.vsync_data = a1;
            ret(c, 0)
        }
        0x74 => {
            let (num, addr) = (arg(c, 0), arg(c, 1));
            if num < 0x100 {
                c.bus.set_ram_u32(SYSCALL_TABLE + num * 4, addr);
            }
            ret(c, 0)
        }
        0x76 => {
            let r = crate::sif::dma_stat(c, arg(c, 0));
            ret(c, r as i64)
        }
        0x77 => {
            let r = crate::sif::set_dma(c, arg(c, 0), arg(c, 1));
            ret(c, r as i64)
        }
        0x78 => {
            if interrupt_variant {
                crate::sif::packet_processed(c);
            }
            ret(c, 0)
        }
        0x79 => {
            crate::sif::set_reg(c, arg(c, 0), arg(c, 1));
            ret(c, 0)
        }
        0x7A => {
            let r = crate::sif::get_reg(c, arg(c, 0));
            ret(c, r as i32 as i64)
        }
        0x7C => {
            let f = arg(c, 0);
            ret(c, if (1..=6).contains(&f) { -1 } else { 0 })
        }
        0x7E => ret(c, 0),
        0x7F => ret(c, crate::bus::RAM_SIZE as i64),
        // FindAddress(start, end, value): libkernl's _InitSys (0x42c1f0) looks up two
        // kernel syscall-table entries and loops until `found - 0x20c` (for 0x42c168)
        // equals `found - 0x168` (for 0x42c130). Answer consistently so both agree on a
        // fake table base in otherwise unused kernel RAM.
        0x83 => {
            const BASE: u32 = 0x8003_0000;
            let off = match arg(c, 2) {
                0x0042_c168 => 0x20c,
                0x0042_c130 => 0x168,
                _ => 0x100,
            };
            ret(c, (BASE + off) as i32 as i64)
        }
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
