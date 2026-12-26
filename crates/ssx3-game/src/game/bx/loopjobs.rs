//! The loop threads as async jobs (`docs/plans/single-loop.md`): the VSync thread, the SND
//! thread and the worker. Each waits for a counter in typed machine state (what its semaphore
//! was), giving the frame driver the machine back until there is a count, and runs one pass.

use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::exec::{Ctx, JobFn};
use ssx3_game_sys::kernel::SndSync;
use std::future::Future;
use std::pin::Pin;

/// Where a thread's pass returns to when it ends (the kernel's thread exit stub).
const THREAD_EXIT: u32 = 0xffff_fff0;

type Fut = Pin<Box<dyn Future<Output = ()>>>;

/// `SND_EeThread` (0x3c19a8) as a job: per tick of the sound driver (its reply handler counts
/// them in [`SndSync`]), one pass of the thread's loop.
pub fn snd_job(mut cx: Ctx) -> Fut {
    Box::pin(async move {
        let (arg, gp, sp) = {
            let c = cx.cpu();
            (c.g[A0][0] as u32, c.g[GP][0], c.g[SP][0])
        };
        loop {
            while cx.cpu().state::<SndSync>().signals == 0 {
                cx.yield_now().await;
            }
            let c = cx.cpu();
            c.state::<SndSync>().signals -= 1;
            c.g[A0][0] = sx(arg);
            c.g[GP][0] = gp;
            c.g[SP][0] = sp;
            c.g[RA][0] = sx(THREAD_EXIT);
            if ssx3_game_sys::snd_ee::ee_thread_pass(c).is_err() {
                return;
            }
        }
    })
}

/// `PS2ExecMan_VSyncThread` (0x31ac08) as a job (`ssx3_game_sys::execman::vsync_thread`).
pub fn vsync_job(mut cx: Ctx) -> Fut {
    Box::pin(async move {
        let this = cx.cpu().g[A0][0] as u32;
        ssx3_game_sys::execman::vsync_thread(&mut cx, this).await;
    })
}

/// The jobs the worker runs as async functions instead of guest calls: (function, job).
pub const WORKER_JOBS: &[(u32, JobFn)] = &[
    (
        0x0022_ebc8,
        crate::game::main::gameloadjob::game_module_load_native,
    ), // GameModule_Load
    (
        0x0023_2568,
        crate::game::main::bootloadjob::init_load_screen_enter_native,
    ), // InitLoadScreen_Enter
];

/// `PS2ExecMan_WorkerThread` (0x31ac60) as a job (`ssx3_game_sys::execman::worker_thread`).
pub fn worker_job(mut cx: Ctx) -> Fut {
    Box::pin(async move {
        let this = cx.cpu().g[A0][0] as u32;
        ssx3_game_sys::execman::worker_thread(&mut cx, this, WORKER_JOBS).await;
    })
}

/// The loop threads, by entry: registered with the kernel for their `StartThread`.
pub const THREAD_JOBS: &[(u32, JobFn)] = &[
    (0x0010_0008, crate::game::bx::mainjob::main_native), // the main thread (crt0's entry)
    (0x0031_ac08, vsync_job),                             // PS2ExecMan_VSyncThread
    (0x003c_19a8, snd_job),                               // SND_EeThread
    (0x0031_ac60, worker_job),                            // PS2ExecMan_WorkerThread
];
