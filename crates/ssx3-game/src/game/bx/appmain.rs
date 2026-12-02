//! `cAppMan::run` and `cAppMan::mainLoop` (`src/bx/appman.cpp`) as async functions of the main
//! job (`docs/plans/single-loop.md`, milestone A): typed control flow, locals in Rust variables.
//! The application object, the execution manager and the modules stay guest objects; their
//! virtual methods are called through the vtables (`vcall`), and the frame wait is the one
//! `.await`. Native code charges no cycles.

use crate::call::{call_ptr, Flow};
use crate::game::bx::mainjob::acall;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::exec::Ctx;
use ssx3_ee_rt::Cpu;

/// The return address the guest sees for these calls.
const RET: u32 = 0x0031_6f34;

// `cAppMan` fields.
const ACTIVE: u32 = 0x00;
const LOADING: u32 = 0x04;
const EXEC: u32 = 0x08;
const TIMER_HZ: u32 = 0x10;
const TIMER_PERIOD: u32 = 0x14;
const TICK: u32 = 0x1c;
const MAX_UPDATE_STEPS: u32 = 0x20;
const GAME_RATE: u32 = 0x24;
const FRAME_RATE: u32 = 0x2c;
const FRAME_RATE_DAMP: u32 = 0x30;
const LOCK_30_FPS: u32 = 0x34;
const LOAD_TIMER: u32 = 0x38;
const LOAD_STATE: u32 = 0x58;
/// The app's own vtable pointer.
const VT: u32 = 0x5c;

// `LoadState`.
const LOAD_IDLE: u32 = 0;
const LOAD_ACTIVE: u32 = 1;
const LOAD_FINISHED: u32 = 2;
const LOAD_END: u32 = 3;

// Callees.
const CHECK_HALT: u32 = 0x0031_7328;
const LOAD_TIMER_START: u32 = 0x0031_7530;
const LOAD_TIMER_UPDATE: u32 = 0x0031_75a0;
const LOAD_TIMER_END: u32 = 0x0031_7600;
const SYNCTASK_RUN: u32 = 0x003e_5928;
const MEM_FRAME_BEGIN: u32 = 0x0031_9d18;
const MEM_FRAME_END: u32 = 0x0031_9d10;

/// Call virtual method `slot` of the vtable at `obj + vtoff` (`{ short delta; short; fn }`
/// entries of 8 bytes) with `this = obj + delta` and the arguments `a1`, `a2`.
fn vcall(
    c: &mut Cpu,
    obj: u32,
    vtoff: u32,
    slot: u32,
    a1: u32,
    a2: u32,
) -> Result<u32, crate::call::Unwound> {
    let vt = c.lw(obj.wrapping_add(vtoff)) as u32;
    let at = vt.wrapping_add(slot * 8);
    let delta = c.lh(at) as u32;
    let f = c.lw(at.wrapping_add(4)) as u32;
    c.g[A0][0] = sx(obj.wrapping_add(delta));
    c.g[A1][0] = sx(a1);
    c.g[A2][0] = sx(a2);
    call_ptr(c, f, RET)?;
    Ok(c.g[V0][0] as u32)
}

fn guest(c: &mut Cpu, f: u32, a0: u32, a1: u32) -> Result<u32, crate::call::Unwound> {
    c.g[A0][0] = sx(a0);
    c.g[A1][0] = sx(a1);
    call_ptr(c, f, RET)?;
    Ok(c.g[V0][0] as u32)
}

fn check_halt(c: &mut Cpu, this: u32) -> Flow {
    guest(c, CHECK_HALT, this, 0).map(|_| ())
}

/// The execution manager's wait (virtual slot 4): the frame wait, an await.
async fn exec_wait(cx: &mut Ctx, exec: u32) -> Flow {
    let c = cx.cpu();
    let vt = c.lw(exec.wrapping_add(8)) as u32;
    let delta = c.lh(vt.wrapping_add(4 * 8)) as u32;
    let f = c.lw(vt.wrapping_add(4 * 8 + 4)) as u32;
    c.g[A0][0] = sx(exec.wrapping_add(delta));
    acall(cx, f, RET).await
}

/// `cAppMan::mainLoop(this)`: the per-frame loop of the active module. Returns when the
/// active module has been shut down (`LoadState` end).
pub(crate) async fn app_main_loop(cx: &mut Ctx, this: u32) -> Flow {
    let mut count: i32 = 0;
    vcall(cx.cpu(), this, VT, 5, 0, 0)?;
    loop {
        let c = cx.cpu();
        let exec = c.lw(this + EXEC) as u32;
        vcall(c, exec, 8, 11, 0, 0)?;
        guest(c, SYNCTASK_RUN, 0, 0)?;
        vcall(c, exec, 8, 12, 0, 0)?;
        match c.lw(this + LOAD_STATE) as u32 {
            LOAD_ACTIVE => {
                if vcall(c, exec, 8, 10, 0, 0)? != 0 {
                    c.sw(this + LOAD_STATE, LOAD_FINISHED as u64);
                    guest(c, LOAD_TIMER_END, this + LOAD_TIMER, 0)?;
                } else {
                    guest(c, LOAD_TIMER_UPDATE, this + LOAD_TIMER, 0)?;
                }
            }
            LOAD_FINISHED => {
                let active = c.lw(this + ACTIVE) as u32;
                if vcall(c, active, 0, 4, 0, 0)? != 0 {
                    check_halt(c, this)?;
                    vcall(c, active, 0, 3, 0, 0)?;
                    check_halt(c, this)?;
                    let cur = c.lw(this + ACTIVE) as u32;
                    if cur != 0 {
                        vcall(c, cur, 0, 1, 3, 0)?;
                    }
                    guest(c, MEM_FRAME_BEGIN, 1, 1)?;
                    guest(c, MEM_FRAME_END, 0, 0)?;
                    count = 0;
                    let next = c.lw(this + LOADING) as u32;
                    c.sw(this + LOADING, 0);
                    c.sw(this + ACTIVE, next as u64);
                    vcall(c, next, 0, 5, 0, 0)?;
                    check_halt(c, this)?;
                    vcall(c, this, VT, 5, 0, 0)?;
                    c.sw(this + FRAME_RATE, 0);
                    c.sw(this + LOAD_STATE, LOAD_IDLE as u64);
                }
            }
            LOAD_END => {
                let active = c.lw(this + ACTIVE) as u32;
                if vcall(c, active, 0, 4, 0, 0)? != 0 {
                    check_halt(c, this)?;
                    vcall(c, active, 0, 3, 0, 0)?;
                    check_halt(c, this)?;
                    let cur = c.lw(this + ACTIVE) as u32;
                    if cur != 0 {
                        vcall(c, cur, 0, 1, 3, 0)?;
                    }
                    c.sw(this + ACTIVE, 0);
                    return Ok(());
                }
            }
            LOAD_IDLE => {
                let loading = c.lw(this + LOADING) as u32;
                if loading != 0 {
                    c.g[AT][0] = 0x4120_0000; // 10.0f
                    c.mtc1(1, 12);
                    guest(c, LOAD_TIMER_START, this + LOAD_TIMER, 0)?;
                    vcall(c, exec, 8, 9, loading, 0)?;
                    c.sw(this + LOAD_STATE, LOAD_ACTIVE as u64);
                }
            }
            _ => {}
        }
        // Updates owed (virtual slot 6 of the app), at most `MaxUpdateSteps` a frame.
        while vcall(c, this, VT, 6, 0, 0)? != 0 {
            count += 1;
            check_halt(c, this)?;
            if (c.lw(this + MAX_UPDATE_STEPS) as i32) < count {
                count += vcall(c, this, VT, 5, 0, 0)? as i32;
                break;
            }
            let tick = c.lw(this + TICK) as u32;
            c.sw(this + TICK, tick.wrapping_add(1) as u64);
            let active = c.lw(this + ACTIVE) as u32;
            vcall(c, active, 0, 6, 0, 0)?;
            check_halt(c, this)?;
        }
        // Render (virtual slot 7 of the active module) once a frame's updates ran.
        let lock = c.lw(this + LOCK_30_FPS) as u32;
        let due = if lock == 1 {
            count >= 2 && {
                let active = c.lw(this + ACTIVE) as u32;
                vcall(c, active, 0, 7, 0, 0)? != 0
            }
        } else {
            lock == 0 && count != 0 && {
                let active = c.lw(this + ACTIVE) as u32;
                vcall(c, active, 0, 7, 0, 0)? != 0
            }
        };
        if due {
            check_halt(c, this)?;
            update_frame_rate(c, this, count);
            count = 0;
        } else {
            let exec = c.lw(this + EXEC) as u32;
            exec_wait(cx, exec).await?;
            check_halt(cx.cpu(), this)?;
        }
    }
}

/// The damped frame rate: `fr = (1 - k) * GameRate * TimerHz / count + k * fr` once there is
/// one, `GameRate * TimerHz / count` for the first (PS2 float arithmetic, the original's order).
fn update_frame_rate(c: &mut Cpu, this: u32, count: i32) {
    c.lwc1(3, this + FRAME_RATE);
    c.mtc1(0, 0);
    c.c_lt_s(0, 3);
    let have = c.fcc();
    c.lwc1(1, this + GAME_RATE);
    c.g[V0][0] = count as i64 as u64;
    if have {
        c.lwc1(2, this + FRAME_RATE_DAMP);
        c.lwc1(5, this + TIMER_HZ);
        c.cvt_s_w(5, 5);
        c.g[AT][0] = 0x3f80_0000;
        c.mtc1(1, 0);
        c.mtc1(V0, 4);
        c.cvt_s_w(4, 4);
        c.mul_s(3, 2, 3);
        c.sub_s(0, 0, 2);
        c.mul_s(0, 0, 1);
        c.mul_s(0, 0, 5);
        c.div_s(0, 0, 4);
        c.add_s(0, 0, 3);
        c.swc1(0, this + FRAME_RATE);
    } else {
        c.lwc1(0, this + TIMER_HZ);
        c.cvt_s_w(0, 0);
        c.mtc1(V0, 2);
        c.cvt_s_w(2, 2);
        c.mul_s(1, 1, 0);
        c.div_s(1, 1, 2);
        c.swc1(1, this + FRAME_RATE);
    }
}

/// `cAppMan::run(this, exec, ac, av)` (`App_Run_MainLoop`, 0x316d60): start the app, wait for the
/// first module to load, run the main loop, shut the app and the execution manager down.
pub(crate) async fn app_run(cx: &mut Ctx, this: u32, exec: u32, ac: u32, av: u32) -> Flow {
    let c = cx.cpu();
    c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x2ef8)); // 1/60
    c.swc1(0, this + TIMER_PERIOD);
    c.sw(this + EXEC, exec as u64);
    c.sw(this + TIMER_HZ, 60);
    vcall(c, exec, 8, 2, 60, 0)?;
    vcall(c, this, VT, 3, ac, av)?;
    let loading = c.lw(this + LOADING) as u32;
    vcall(c, exec, 8, 9, loading, 0)?;
    // Load the first module, pumping the execution manager and the sync tasks.
    while vcall(cx.cpu(), exec, 8, 10, 0, 0)? == 0 {
        let c = cx.cpu();
        vcall(c, exec, 8, 11, 0, 0)?;
        guest(c, SYNCTASK_RUN, 0, 0)?;
        vcall(c, exec, 8, 12, 0, 0)?;
        exec_wait(cx, exec).await?;
        check_halt(cx.cpu(), this)?;
    }
    let c = cx.cpu();
    let next = c.lw(this + LOADING) as u32;
    c.sw(this + LOADING, 0);
    c.sw(this + ACTIVE, next as u64);
    vcall(c, next, 0, 5, 0, 0)?;
    c.sw(this + LOAD_STATE, 0);
    app_main_loop(cx, this).await?;
    let c = cx.cpu();
    vcall(c, this, VT, 4, 0, 0)?;
    vcall(c, exec, 8, 3, 0, 0)?;
    let exec = c.lw(this + EXEC) as u32;
    if exec != 0 {
        vcall(c, exec, 8, 1, 3, 0)?;
    }
    c.g[V0][0] = 0;
    Ok(())
}
