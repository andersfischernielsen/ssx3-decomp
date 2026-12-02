//! The main thread as a typed async job (`docs/plans/single-loop.md`, milestone A): crt0's entry,
//! `ssx_main` (with `appmain.rs`: the app run and its frame loop) and the frame wait. Calls on
//! this chain go through [`acall`], which runs the typed functions for their addresses and the
//! guest function otherwise; the frame wait is the await.

use crate::call::{call_ptr, returned, Flow};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::exec::Ctx;
use ssx3_ee_rt::Cpu;

/// `entry` (0x100008), the program entry, as a job: clear the BSS, set up the main thread
/// (`InitMainThread`: gp, stack, argument block) and the heap (`InitHeap`), run the two
/// runtime inits, enable interrupts, call the game main with the argument block, then `exit`.
async fn crt_entry(cx: &mut Ctx) -> Flow {
    use crate::call::gcall;
    let c = cx.cpu();
    // BSS: 0x4a4c00 .. 0x53f115, a quadword at a time.
    let end = 0x0054_0000u32.wrapping_sub(0xeeb);
    let mut a = 0x004a_4c00u32;
    while a < end {
        c.sq(0, a);
        a = a.wrapping_add(0x10);
    }
    // InitMainThread(gp, stack base, stack size, args, return handler) -> stack top.
    c.g[A0][0] = sx(0x004a_30f0);
    c.g[A1][0] = sx(0x01fe_0000);
    c.g[A2][0] = sx(0x2_0000);
    c.g[A3][0] = sx(0x004a_5c00);
    c.g[T0][0] = sx(0x0010_01d0);
    c.g[GP][0] = c.g[A0][0];
    c.g[V1][0] = 0x3c;
    c.pc = 0x0010_017c;
    c.syscall(0x0010_0178);
    c.g[SP][0] = c.g[V0][0];
    // InitHeap(start, size).
    c.g[A0][0] = sx(0x0054_0000u32.wrapping_sub(0xeeb));
    c.g[A1][0] = sx(0u32.wrapping_sub(1));
    c.g[V1][0] = 0x3d;
    c.pc = 0x0010_0198;
    c.syscall(0x0010_0194);
    gcall(c, 0x0042_c300, [])?;
    gcall(c, 0x0042_4020, [])?;
    c.ei();
    let args = 0x004a_5c00u32;
    let (argc, argv) = (c.lw(args) as u32, args + 4);
    ssx_main(cx, argc, argv).await?;
    let c = cx.cpu();
    let code = c.g[V0][0] as u32;
    gcall(c, 0x0042_c6e8, [code])?; // exit
    Ok(())
}

use crate::game::bx::memblockman::{
    EXEC_FRAME_SEMA, EXEC_POST_WAIT_SLOT, EXEC_PRE_WAIT_SLOT, EXEC_VT, EXEC_WAITING, POLL_SEMA,
};

/// `call_ptr` for the main thread's chain: the jobs of this file run for their addresses.
pub(crate) async fn acall(cx: &mut Ctx, target: u32, ret: u32) -> Flow {
    let c = cx.cpu();
    c.g[RA][0] = sx(ret);
    c.pc = target;
    let (a0, a1) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
    match target {
        0x0031_af80 => {
            Box::pin(ssx_main(cx, a0, a1)).await?;
            cx.cpu().pc = ret;
        }
        0x0031_aa58 => {
            Box::pin(wait_frame(cx, a0)).await?;
            cx.cpu().pc = ret;
        }
        _ => return call_ptr(cx.cpu(), target, ret),
    }
    returned(cx.cpu(), ret)
}

/// `WaitSema(id)` for a job: poll the semaphore (`PollSema` takes a count when there is one)
/// and give the frame driver the machine back until there is.
pub(crate) async fn wait_sema(cx: &mut Ctx, id: u32) -> Flow {
    loop {
        let c = cx.cpu();
        if (c.hooks.poll_sema)(c, id as i32) {
            return Ok(());
        }
        cx.yield_now().await;
    }
}

/// `cPS2ExecutionMan::wait` (`PS2ExecMan_WaitFrame`, 0x31aa58): mark the manager waiting, run
/// the pre-wait hook, wait for the frame semaphore (the VSync task signals it), clear the flag,
/// drain the semaphore, run the post-wait hook.
async fn wait_frame(cx: &mut Ctx, this: u32) -> Flow {
    use crate::call::{gcall, gvcall};
    let c = cx.cpu();
    c.sw(this + EXEC_WAITING, 1);
    gvcall(c, this, EXEC_VT, EXEC_PRE_WAIT_SLOT / 8, &[])?;
    let sema = c.lw(this + EXEC_FRAME_SEMA) as u32;
    wait_sema(cx, sema).await?;
    let c = cx.cpu();
    c.sw(this + EXEC_WAITING, 0);
    while gcall(c, POLL_SEMA, [sema])? == sema {}
    gvcall(c, this, EXEC_VT, EXEC_POST_WAIT_SLOT / 8, &[])?;
    Ok(())
}

/// The main thread (crt0's entry) as a registered job (`NATIVE_JOBS`).
pub fn main_native(mut cx: Ctx) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()>>> {
    Box::pin(async move {
        if crt_entry(&mut cx).await.is_err() {
            let c = cx.cpu();
            let pc = c.pc;
            (c.hooks.fatal)(c, pc, "main thread job unwound");
        }
    })
}

/// `ssx_main(argc, argv)` (0x31af80): system init, the execution manager, the application.
pub(crate) async fn ssx_main(cx: &mut Ctx, ac: u32, av: u32) -> Flow {
    use crate::game::bx::appmain::app_run;
    let c = cx.cpu();
    let call = |c: &mut Cpu, f: u32, a: [u32; 4]| -> Flow {
        for (i, v) in a.iter().enumerate() {
            c.g[A0 + i][0] = sx(*v);
        }
        call_ptr(c, f, 0x0031_afa0)
    };
    call(c, 0x0040_fc90, [ac, av, 0, 0])?;
    call(c, 0x0031_adb0, [0; 4])?; // ssx_SystemInit
    call(
        c,
        0x0031_7d70,
        [0x1_42c0, 0x0049_0000u32.wrapping_sub(0x2518), 0, 0],
    )?; // EA_MemAllocNamed
    let exec = c.g[V0][0] as u32;
    call(c, 0x0031_7458, [exec, 0, 0, 0])?; // PS2ExecMan_ctor
    c.sw(exec + 8, sx(0x0049_0000u32.wrapping_sub(0x2498)));
    let app = c.lw((c.g[GP][0] as u32).wrapping_add(0x2a74)) as u32;
    app_run(cx, app, exec, ac, av).await
}
