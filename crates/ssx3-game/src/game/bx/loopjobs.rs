//! The loop threads as async jobs (`docs/plans/single-loop.md`, milestone B): the VSync thread,
//! the SND thread and the worker. Each waits for the semaphore of its loop (a `PollSema` poll
//! that gives the frame driver the machine back until there is a count) and runs one pass.

use crate::call::{gcall, Flow};
use crate::game::bx::mainjob::wait_sema;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::exec::{Ctx, JobFn};
use ssx3_ee_rt::task::TaskSpec;
use std::future::Future;
use std::pin::Pin;

/// Where a thread's pass returns to when it ends (the kernel's thread exit stub).
const THREAD_EXIT: u32 = 0xffff_fff0;

type Fut = Pin<Box<dyn Future<Output = ()>>>;

/// `loop { WaitSema(spec.sema); spec.run }` for a thread whose argument is in `a0`.
async fn task_loop(mut cx: Ctx, spec: TaskSpec) {
    let (arg, gp, sp) = {
        let c = cx.cpu();
        (c.g[A0][0] as u32, c.g[GP][0], c.g[SP][0])
    };
    loop {
        let id = (spec.sema)(cx.cpu(), arg) as u32;
        if wait_sema(&mut cx, id).await.is_err() {
            return;
        }
        let c = cx.cpu();
        c.g[A0][0] = sx(arg);
        c.g[GP][0] = gp;
        c.g[SP][0] = sp;
        c.g[RA][0] = sx(THREAD_EXIT);
        if !(spec.run)(c, arg) {
            return;
        }
    }
}

pub fn vsync_job(cx: Ctx) -> Fut {
    Box::pin(task_loop(cx, crate::game::bx::memblockman::VSYNC_TASK))
}

pub fn snd_job(cx: Ctx) -> Fut {
    Box::pin(task_loop(cx, crate::game::lib::snd::SND_TASK))
}

/// The jobs the worker runs as async functions instead of guest calls: (function, job).
pub const WORKER_JOBS: &[(u32, JobFn)] = &[
    (
        0x0022_ebc8,
        crate::game::main::gameload::game_module_load_native,
    ), // GameModule_Load
    (
        0x0023_2568,
        crate::game::main::bootloadjob::init_load_screen_enter_native,
    ), // InitLoadScreen_Enter
];

/// `PS2ExecMan_WorkerThread` (0x31ac60): wait for a job, run it (its `vtable[0x10]`, an async job
/// when it has one), clear the slot; at shutdown wake the owner and free the thread.
pub fn worker_job(mut cx: Ctx) -> Fut {
    Box::pin(async move {
        let this = cx.cpu().g[A0][0] as u32;
        let slot = this.wrapping_add(0x1_0000);
        loop {
            let sema = cx.cpu().lw(slot + 0x4044) as u32;
            if wait_sema(&mut cx, sema).await.is_err() {
                return;
            }
            let c = cx.cpu();
            if c.lw(this + 0x20) != 0 {
                let owner = c.lw(this + 0x10) as u32;
                let _ = gcall(c, 0x0042_3cd0, [owner]);
                let _ = gcall(c, 0x0042_3cc0, []);
                return;
            }
            let job = c.lw(slot + 0x4048) as u32;
            let vt = c.lw(job) as u32;
            let delta = c.lh(vt + 0x10) as u32;
            let f = c.lw(vt + 0x14) as u32;
            let this_adj = job.wrapping_add(delta);
            let r: Flow = match WORKER_JOBS.iter().find(|(a, _)| *a == f) {
                Some((_, j)) => {
                    cx.cpu().g[A0][0] = sx(this_adj);
                    j(cx.child()).await;
                    Ok(())
                }
                None => gcall(cx.cpu(), f, [this_adj]).map(|_| ()),
            };
            if r.is_err() {
                return;
            }
            cx.cpu().sw(slot + 0x4048, 0);
        }
    })
}

/// The loop threads, by entry: registered with the kernel for their `StartThread`.
pub const THREAD_JOBS: &[(u32, JobFn)] = &[
    (0x0010_0008, crate::game::bx::mainjob::main_native), // the main thread (crt0's entry)
    (0x0031_ac08, vsync_job),                             // PS2ExecMan_VSyncThread
    (0x003c_19a8, snd_job),                               // SND_EeThread
    (0x0031_ac60, worker_job),                            // PS2ExecMan_WorkerThread
];
