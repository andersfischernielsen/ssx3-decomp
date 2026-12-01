//! The main thread's code as async jobs (`docs/plans/single-loop.md`, milestone A): crt0's entry,
//! `ssx_main`, `App_Run_MainLoop`, `App_RunModuleLoop` and the frame wait. The bodies are the
//! register-level ports with every call going through [`acall`], which runs the jobs of this
//! file for their addresses and the guest function otherwise; the frame wait is the only await.

use crate::abi::r32;
use crate::call::{call_ptr, returned, Flow, Frame};
use crate::events::{back_edge_unwinds, deliver_event_here, event_due};
use crate::guest::Addr;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::exec::Ctx;
use ssx3_ee_rt::funcs::call_indirect;

/// `entry` (0x100008) as a job: the program entry up to the game main.
pub(crate) async fn crt_entry_job(cx: &mut ssx3_ee_rt::exec::Ctx) -> Flow {
    let c = unsafe { &mut *cx.raw() };
    let mut pc: u32 = c.pc;
    // The straight-line twin charges the tail's 32 cycles before the first syscall; the
    // resumable twin charges them per block. Both are 105 + the loop, but the calls see
    // `cycles`, so a run from the start charges up front.
    let straight = pc == 0x0010_0008;
    loop {
        match pc {
            0x00100008 => {
                c.cycles += 62;
                c.padduw(1, 0, 0);
                c.padduw(2, 0, 0);
                c.padduw(3, 0, 0);
                c.padduw(4, 0, 0);
                c.padduw(5, 0, 0);
                c.padduw(6, 0, 0);
                c.padduw(7, 0, 0);
                c.padduw(8, 0, 0);
                c.padduw(9, 0, 0);
                c.padduw(10, 0, 0);
                c.padduw(11, 0, 0);
                c.padduw(12, 0, 0);
                c.padduw(13, 0, 0);
                c.padduw(14, 0, 0);
                c.padduw(15, 0, 0);
                c.padduw(16, 0, 0);
                c.padduw(17, 0, 0);
                c.padduw(18, 0, 0);
                c.padduw(19, 0, 0);
                c.padduw(20, 0, 0);
                c.padduw(21, 0, 0);
                c.padduw(22, 0, 0);
                c.padduw(23, 0, 0);
                c.padduw(24, 0, 0);
                c.padduw(25, 0, 0);
                c.padduw(28, 0, 0);
                c.padduw(29, 0, 0);
                c.padduw(30, 0, 0);
                c.padduw(31, 0, 0);
                c.hi[0] = 0u64;
                c.hi[1] = 0u64;
                c.lo[0] = 0u64;
                c.lo[1] = 0u64;
                c.mtsah(0, 0);
                c.mtc1(0, 0);
                c.mtc1(0, 1);
                c.mtc1(0, 2);
                c.mtc1(0, 3);
                c.mtc1(0, 4);
                c.mtc1(0, 5);
                c.mtc1(0, 6);
                c.mtc1(0, 7);
                c.mtc1(0, 8);
                c.mtc1(0, 9);
                c.mtc1(0, 10);
                c.mtc1(0, 11);
                c.mtc1(0, 12);
                c.mtc1(0, 13);
                c.mtc1(0, 14);
                c.mtc1(0, 15);
                c.mtc1(0, 16);
                c.mtc1(0, 17);
                c.mtc1(0, 18);
                c.mtc1(0, 19);
                c.mtc1(0, 20);
                c.mtc1(0, 21);
                c.mtc1(0, 22);
                c.mtc1(0, 23);
                c.mtc1(0, 24);
                c.mtc1(0, 25);
                c.mtc1(0, 26);
                c.mtc1(0, 27);
                pc = 0x00100100;
                continue;
            }
            0x00100100 => {
                c.cycles += 11;
                c.mtc1(0, 28);
                c.mtc1(0, 29);
                c.mtc1(0, 30);
                c.mtc1(0, 31);
                c.adda_s(0, 1);
                c.ctc1(0, 31);
                c.g[V0][0] = 0x4a0000;
                c.g[V1][0] = 0x540000;
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x4c00));
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0xeeb));
                pc = 0x0010012c;
                continue;
            }
            0x0010012c => {
                c.cycles += 7;
                c.sq(0, c.g[V0][0] as u32);
                c.g[AT][0] = (c.g[V0][0] < c.g[V1][0]) as u64;
                let t = c.g[AT][0] != 0u64;
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x10));
                if t {
                    if back_edge_unwinds(c, 0x0010012c) {
                        return Ok(());
                    }
                    pc = 0x0010012c;
                    continue;
                }
                pc = 0x00100148;
                continue;
            }
            0x00100148 => {
                c.cycles += if straight { 32 } else { 22 };
                c.g[A0][0] = 0x4a0000;
                c.g[A1][0] = 0x1fe0000;
                c.g[A2][0] = 0x20000;
                c.g[A3][0] = 0x4a0000;
                c.g[T0][0] = 0x100000;
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x30f0));
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x0));
                c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x0));
                c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x5c00));
                c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_add(0x1d0));
                c.g[GP][0] = c.g[A0][0];
                c.g[V1][0] = 0x3c;
                c.pc = 0x0010017c;
                c.syscall(0x00100178);
                if c.pc != 0x0010017c {
                    return Ok(());
                }
                if event_due(c) {
                    deliver_event_here(c, 0x0010017c);
                }
                c.g[SP][0] = c.g[V0][0];
                c.g[A0][0] = 0x540000;
                c.g[A1][0] = 0x0;
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0xeeb));
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1));
                c.g[V1][0] = 0x3d;
                c.pc = 0x00100198;
                c.syscall(0x00100194);
                if c.pc != 0x00100198 {
                    return Ok(());
                }
                if event_due(c) {
                    deliver_event_here(c, 0x00100198);
                }
                c.g[RA][0] = sx(0x001001a0);
                acall(cx, 0x0042c300, 0x001001a0).await?;
                pc = 0x001001a0;
                continue;
            }
            0x001001a0 => {
                if !straight {
                    c.cycles += 2;
                }
                c.g[RA][0] = sx(0x001001a8);
                c.g[A0][0] = 0u64;
                acall(cx, 0x00424020, 0x001001a8).await?;
                pc = 0x001001a8;
                continue;
            }
            0x001001a8 => {
                if !straight {
                    c.cycles += 6;
                }
                c.ei();
                c.g[V0][0] = 0x4a0000;
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x5c00));
                c.g[A0][0] = c.lw(c.g[V0][0] as u32);
                c.g[RA][0] = sx(0x001001c0);
                c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x4));
                acall(cx, 0x0031af80, 0x001001c0).await?;
                pc = 0x001001c0;
                continue;
            }
            0x001001c0 => {
                if !straight {
                    c.cycles += 2;
                }
                c.g[A0][0] = c.g[V0][0];
                c.pc = 0x0042c6e8;
                call_indirect(c, 0x0042c6e8);
                return Ok(());
            }
            _ => {
                c.jump_out(pc, 0x00100008, 0x001001c8);
                return Ok(());
            }
        }
    }
    Ok(())
}

/// `ssx_main` (0x31af80) as a job.
pub(crate) async fn ssx_main_job(cx: &mut ssx3_ee_rt::exec::Ctx) -> Flow {
    let c = unsafe { &mut *cx.raw() };
    let mut pc: u32 = c.pc;
    // The main body charges all 34 cycles up front (the `__entries` twin
    // charges them block by block); a body entered at the start does the same.
    let mut pre = false;
    loop {
        match pc {
            0x0031af80 => {
                c.cycles += 34;
                pre = true;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x40));
                c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x20));
                c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x10));
                c.g[S1][0] = c.g[A0][0];
                c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
                c.sd(c.g[SP][0] as u32, c.g[RA][0]);
                c.g[RA][0] = sx(0x0031afa0);
                c.g[S2][0] = c.g[A1][0];
                acall(cx, 0x0040fc90, 0x0031afa0).await?;
                pc = 0x0031afa0;
                continue;
            }
            0x0031afa0 => {
                if !pre {
                    c.cycles += 2;
                }
                c.g[RA][0] = sx(0x0031afa8);
                acall(cx, 0x0031adb0, 0x0031afa8).await?;
                pc = 0x0031afa8;
                continue;
            }
            0x0031afa8 => {
                if !pre {
                    c.cycles += 7;
                }
                c.g[A1][0] = 0x490000;
                c.g[A0][0] = 0x10000;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x2518));
                c.g[A2][0] = 0u64;
                c.g[A3][0] = 0u64;
                c.g[RA][0] = sx(0x0031afc4);
                c.g[A0][0] = c.g[A0][0] | 0x42c0;
                acall(cx, 0x00317d70, 0x0031afc4).await?;
                pc = 0x0031afc4;
                continue;
            }
            0x0031afc4 => {
                if !pre {
                    c.cycles += 3;
                }
                c.g[S0][0] = c.g[V0][0];
                c.g[RA][0] = sx(0x0031afd0);
                c.g[A0][0] = c.g[S0][0];
                acall(cx, 0x00317458, 0x0031afd0).await?;
                pc = 0x0031afd0;
                continue;
            }
            0x0031afd0 => {
                if !pre {
                    c.cycles += 8;
                }
                c.g[V1][0] = 0x490000;
                c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x2a74));
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x2498));
                c.g[A1][0] = c.g[S0][0];
                c.sw((c.g[S0][0] as u32).wrapping_add(0x8), c.g[V1][0]);
                c.g[A2][0] = c.g[S1][0];
                c.g[RA][0] = sx(0x0031aff0);
                c.g[A3][0] = c.g[S2][0];
                acall(cx, 0x00316d60, 0x0031aff0).await?;
                pc = 0x0031aff0;
                continue;
            }
            0x0031aff0 => {
                if !pre {
                    c.cycles += 6;
                }
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
                c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x20));
                c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x10));
                c.g[RA][0] = c.ld(c.g[SP][0] as u32);
                let t = c.g[RA][0] as u32;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
                c.pc = t;
                return Ok(());
            }
            _ => {
                c.jump_out(pc, 0x0031af80, 0x0031b008);
                return Ok(());
            }
        }
    }
    Ok(())
}

/// `App_Run_MainLoop` (0x316d60) as a job.
pub(crate) async fn app_run_main_loop_job(cx: &mut ssx3_ee_rt::exec::Ctx) -> Flow {
    let c = unsafe { &mut *cx.raw() };
    let mut pc: u32 = c.pc;
    loop {
        match pc {
            0x00316d60 => {
                c.cycles += 20;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x40));
                c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x2ef8));
                c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x10));
                c.g[V0][0] = 0x3c;
                c.g[S2][0] = c.g[A0][0];
                c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
                c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x20));
                c.g[A0][0] = c.g[A1][0];
                c.sd(c.g[SP][0] as u32, c.g[RA][0]);
                c.g[S1][0] = c.g[A2][0];
                c.swc1(0, (c.g[S2][0] as u32).wrapping_add(0x14));
                c.g[S0][0] = c.g[A3][0];
                c.sw((c.g[S2][0] as u32).wrapping_add(0x8), c.g[A0][0]);
                c.g[A1][0] = 0x3c;
                c.sw((c.g[S2][0] as u32).wrapping_add(0x10), c.g[V0][0]);
                c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x8));
                c.g[V1][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x10));
                c.g[A2][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x14));
                let t = c.g[A2][0] as u32;
                c.g[RA][0] = sx(0x00316db0);
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                acall(cx, t, 0x00316db0).await?;
                pc = 0x00316db0;
                continue;
            }
            0x00316db0 => {
                c.cycles += 7;
                c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x5c));
                c.g[A2][0] = c.g[S0][0];
                c.g[A1][0] = c.g[S1][0];
                c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x18));
                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x1c));
                let t = c.g[V1][0] as u32;
                c.g[RA][0] = sx(0x00316dcc);
                c.g[A0][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                acall(cx, t, 0x00316dcc).await?;
                pc = 0x00316dcc;
                continue;
            }
            0x00316dcc => {
                c.cycles += 7;
                c.g[A2][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x8));
                c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x4));
                c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                let t = c.g[V1][0] as u32;
                c.g[RA][0] = sx(0x00316de8);
                c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                acall(cx, t, 0x00316de8).await?;
                pc = 0x00316de8;
                continue;
            }
            0x00316de8 => {
                c.cycles += 2;
                let t = true;
                c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x8));
                if t {
                    pc = 0x00316e48;
                    continue;
                }
                pc = 0x00316df0;
                continue;
            }
            0x00316df0 => {
                c.cycles += 5;
                c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x8));
                c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x58));
                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x5c));
                let t = c.g[V1][0] as u32;
                c.g[RA][0] = sx(0x00316e04);
                c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                acall(cx, t, 0x00316e04).await?;
                pc = 0x00316e04;
                continue;
            }
            0x00316e04 => {
                c.cycles += 2;
                c.g[RA][0] = sx(0x00316e0c);
                c.g[A0][0] = 0u64;
                acall(cx, 0x003e5928, 0x00316e0c).await?;
                pc = 0x00316e0c;
                continue;
            }
            0x00316e0c => {
                c.cycles += 6;
                c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x8));
                c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x8));
                c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x60));
                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x64));
                let t = c.g[V1][0] as u32;
                c.g[RA][0] = sx(0x00316e24);
                c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                acall(cx, t, 0x00316e24).await?;
                pc = 0x00316e24;
                continue;
            }
            0x00316e24 => {
                c.cycles += 6;
                c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x8));
                c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x8));
                c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x20));
                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x24));
                let t = c.g[V1][0] as u32;
                c.g[RA][0] = sx(0x00316e3c);
                c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                acall(cx, t, 0x00316e3c).await?;
                pc = 0x00316e3c;
                continue;
            }
            0x00316e3c => {
                c.cycles += 2;
                c.g[RA][0] = sx(0x00316e44);
                c.g[A0][0] = c.g[S2][0];
                acall(cx, 0x00317328, 0x00316e44).await?;
                pc = 0x00316e44;
                continue;
            }
            0x00316e44 => {
                c.cycles += 1;
                c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x8));
                pc = 0x00316e48;
                continue;
            }
            0x00316e48 => {
                c.cycles += 5;
                c.g[V1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x8));
                c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x50));
                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x54));
                let t = c.g[V0][0] as u32;
                c.g[RA][0] = sx(0x00316e5c);
                c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                acall(cx, t, 0x00316e5c).await?;
                pc = 0x00316e5c;
                continue;
            }
            0x00316e5c => {
                c.cycles += 2;

                if c.g[V0][0] == 0u64 {
                    c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x8));
                    if back_edge_unwinds(c, 0x00316df0) {
                        return Ok(());
                    }
                    pc = 0x00316df0;
                    continue;
                }
                pc = 0x00316e64;
                continue;
            }
            0x00316e64 => {
                c.cycles += 8;
                c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x4));
                c.sw((c.g[S2][0] as u32).wrapping_add(0x4), 0u64);
                c.sw(c.g[S2][0] as u32, c.g[A0][0]);
                c.g[V0][0] = c.lw(c.g[A0][0] as u32);
                c.g[V1][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x28));
                c.g[A1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x2c));
                let t = c.g[A1][0] as u32;
                c.g[RA][0] = sx(0x00316e84);
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                acall(cx, t, 0x00316e84).await?;
                pc = 0x00316e84;
                continue;
            }
            0x00316e84 => {
                c.cycles += 3;
                c.sw((c.g[S2][0] as u32).wrapping_add(0x58), 0u64);
                c.g[RA][0] = sx(0x00316e90);
                c.g[A0][0] = c.g[S2][0];
                acall(cx, 0x00316f00, 0x00316e90).await?;
                pc = 0x00316e90;
                continue;
            }
            0x00316e90 => {
                c.cycles += 5;
                c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x5c));
                c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x20));
                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x24));
                let t = c.g[V1][0] as u32;
                c.g[RA][0] = sx(0x00316ea4);
                c.g[A0][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                acall(cx, t, 0x00316ea4).await?;
                pc = 0x00316ea4;
                continue;
            }
            0x00316ea4 => {
                c.cycles += 6;
                c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x8));
                c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x8));
                c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x18));
                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x1c));
                let t = c.g[V1][0] as u32;
                c.g[RA][0] = sx(0x00316ebc);
                c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                acall(cx, t, 0x00316ebc).await?;
                pc = 0x00316ebc;
                continue;
            }
            0x00316ebc => {
                c.cycles += 3;
                c.g[A2][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x8));
                let t = c.g[A2][0] == 0u64;
                c.g[A1][0] = 0x3;
                if t {
                    pc = 0x00316edc;
                    continue;
                }
                pc = 0x00316ec8;
                continue;
            }
            0x00316ec8 => {
                c.cycles += 5;
                c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x8));
                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                let t = c.g[V1][0] as u32;
                c.g[RA][0] = sx(0x00316edc);
                c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                acall(cx, t, 0x00316edc).await?;
                pc = 0x00316edc;
                continue;
            }
            0x00316edc => {
                c.cycles += 7;
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
                c.g[V0][0] = 0u64;
                c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x20));
                c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x10));
                c.g[RA][0] = c.ld(c.g[SP][0] as u32);
                let t = c.g[RA][0] as u32;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
                c.pc = t;
                return Ok(());
            }
            _ => {
                c.jump_out(pc, 0x00316d60, 0x00316ef8);
                return Ok(());
            }
        }
    }
    Ok(())
}

/// `App_RunModuleLoop` (0x316f00) as a job: the frame loop.
pub(crate) async fn app_run_module_loop_job(cx: &mut ssx3_ee_rt::exec::Ctx) -> Flow {
    let c = unsafe { &mut *cx.raw() };
    let mut pc: u32 = c.pc;
    loop {
        match pc {
            0x00316f00 => {
                c.cycles += 13;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x40));
                c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
                c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x20));
                c.g[S0][0] = c.g[A0][0];
                c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x10));
                c.g[S1][0] = 0u64;
                c.sd(c.g[SP][0] as u32, c.g[RA][0]);
                c.g[S2][0] = 0x1;
                c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x5c));
                c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x28));
                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x2c));
                let t = c.g[V0][0] as u32;
                c.g[RA][0] = sx(0x00316f34);
                c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                acall(cx, t, 0x00316f34).await?;
                pc = 0x00316f34;
                continue;
            }
            0x00316f34 => {
                c.cycles += 1;
                pc = 0x00316f38;
                continue;
            }
            0x00316f38 => {
                c.cycles += 1;
                c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                pc = 0x00316f3c;
                continue;
            }
            0x00316f3c => {
                c.cycles += 5;
                c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x8));
                c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x58));
                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x5c));
                let t = c.g[V1][0] as u32;
                c.g[RA][0] = sx(0x00316f50);
                c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                acall(cx, t, 0x00316f50).await?;
                pc = 0x00316f50;
                continue;
            }
            0x00316f50 => {
                c.cycles += 2;
                c.g[RA][0] = sx(0x00316f58);
                c.g[A0][0] = 0u64;
                acall(cx, 0x003e5928, 0x00316f58).await?;
                pc = 0x00316f58;
                continue;
            }
            0x00316f58 => {
                c.cycles += 6;
                c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x8));
                c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x60));
                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x64));
                let t = c.g[V1][0] as u32;
                c.g[RA][0] = sx(0x00316f70);
                c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                acall(cx, t, 0x00316f70).await?;
                pc = 0x00316f70;
                continue;
            }
            0x00316f70 => {
                c.cycles += 3;
                c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x58));
                let t = c.g[V1][0] == c.g[S2][0];
                c.g[V0][0] = ((c.g[V1][0] as i64) < 2i64) as u64;
                if t {
                    pc = 0x00316fac;
                    continue;
                }
                pc = 0x00316f7c;
                continue;
            }
            0x00316f7c => {
                c.cycles += 2;
                let t = c.g[V0][0] == 0u64;
                c.g[V0][0] = 0x2;
                if t {
                    pc = 0x00316f94;
                    continue;
                }
                pc = 0x00316f84;
                continue;
            }
            0x00316f84 => {
                c.cycles += 2;

                if c.g[V1][0] == 0u64 {
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                    pc = 0x00317140;
                    continue;
                }
                pc = 0x00316f8c;
                continue;
            }
            0x00316f8c => {
                c.cycles += 2;
                let t = true;
                c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x5c));
                if t {
                    pc = 0x003171c8;
                    continue;
                }
                pc = 0x00316f94;
                continue;
            }
            0x00316f94 => {
                c.cycles += 2;
                let t = c.g[V1][0] == c.g[V0][0];
                c.g[V0][0] = 0x3;
                if t {
                    pc = 0x00316ff4;
                    continue;
                }
                pc = 0x00316f9c;
                continue;
            }
            0x00316f9c => {
                c.cycles += 2;

                if c.g[V1][0] == c.g[V0][0] {
                    c.g[A1][0] = c.lw(c.g[S0][0] as u32);
                    pc = 0x003170bc;
                    continue;
                }
                pc = 0x00316fa4;
                continue;
            }
            0x00316fa4 => {
                c.cycles += 2;
                let t = true;
                c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x5c));
                if t {
                    pc = 0x003171c8;
                    continue;
                }
                pc = 0x00316fac;
                continue;
            }
            0x00316fac => {
                c.cycles += 6;
                c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                c.g[V1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x8));
                c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x50));
                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x54));
                let t = c.g[V0][0] as u32;
                c.g[RA][0] = sx(0x00316fc4);
                c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                acall(cx, t, 0x00316fc4).await?;
                pc = 0x00316fc4;
                continue;
            }
            0x00316fc4 => {
                c.cycles += 2;
                let t = c.g[V0][0] == 0u64;
                c.g[V0][0] = 0x2;
                if t {
                    pc = 0x00316fe4;
                    continue;
                }
                pc = 0x00316fcc;
                continue;
            }
            0x00316fcc => {
                c.cycles += 4;
                c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x38));
                c.sw((c.g[S0][0] as u32).wrapping_add(0x58), c.g[V0][0]);
                c.g[RA][0] = sx(0x00316fdc);
                acall(cx, 0x00317600, 0x00316fdc).await?;
                pc = 0x00316fdc;
                continue;
            }
            0x00316fdc => {
                c.cycles += 2;
                let t = true;
                c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x5c));
                if t {
                    pc = 0x003171c8;
                    continue;
                }
                pc = 0x00316fe4;
                continue;
            }
            0x00316fe4 => {
                c.cycles += 2;
                c.g[RA][0] = sx(0x00316fec);
                c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x38));
                acall(cx, 0x003175a0, 0x00316fec).await?;
                pc = 0x00316fec;
                continue;
            }
            0x00316fec => {
                c.cycles += 2;
                let t = true;
                c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x5c));
                if t {
                    pc = 0x003171c8;
                    continue;
                }
                pc = 0x00316ff4;
                continue;
            }
            0x00316ff4 => {
                c.cycles += 6;
                c.g[A1][0] = c.lw(c.g[S0][0] as u32);
                c.g[V1][0] = c.lw(c.g[A1][0] as u32);
                c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x20));
                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x24));
                let t = c.g[V0][0] as u32;
                c.g[RA][0] = sx(0x0031700c);
                c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                acall(cx, t, 0x0031700c).await?;
                pc = 0x0031700c;
                continue;
            }
            0x0031700c => {
                c.cycles += 2;

                if c.g[V0][0] == 0u64 {
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x5c));
                    pc = 0x003171c8;
                    continue;
                }
                pc = 0x00317014;
                continue;
            }
            0x00317014 => {
                c.cycles += 2;
                c.g[RA][0] = sx(0x0031701c);
                c.g[A0][0] = c.g[S0][0];
                acall(cx, 0x00317328, 0x0031701c).await?;
                pc = 0x0031701c;
                continue;
            }
            0x0031701c => {
                c.cycles += 6;
                c.g[A1][0] = c.lw(c.g[S0][0] as u32);
                c.g[V0][0] = c.lw(c.g[A1][0] as u32);
                c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x18));
                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x1c));
                let t = c.g[V1][0] as u32;
                c.g[RA][0] = sx(0x00317034);
                c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                acall(cx, t, 0x00317034).await?;
                pc = 0x00317034;
                continue;
            }
            0x00317034 => {
                c.cycles += 2;
                c.g[RA][0] = sx(0x0031703c);
                c.g[A0][0] = c.g[S0][0];
                acall(cx, 0x00317328, 0x0031703c).await?;
                pc = 0x0031703c;
                continue;
            }
            0x0031703c => {
                c.cycles += 3;
                c.g[A2][0] = c.lw(c.g[S0][0] as u32);
                let t = c.g[A2][0] == 0u64;
                c.g[A1][0] = 0x3;
                if t {
                    pc = 0x0031705c;
                    continue;
                }
                pc = 0x00317048;
                continue;
            }
            0x00317048 => {
                c.cycles += 5;
                c.g[V0][0] = c.lw(c.g[A2][0] as u32);
                c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x8));
                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                let t = c.g[V1][0] as u32;
                c.g[RA][0] = sx(0x0031705c);
                c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                acall(cx, t, 0x0031705c).await?;
                pc = 0x0031705c;
                continue;
            }
            0x0031705c => {
                c.cycles += 3;
                c.g[A1][0] = 0x1;
                c.g[RA][0] = sx(0x00317068);
                c.g[A0][0] = 0x1;
                acall(cx, 0x00319d18, 0x00317068).await?;
                pc = 0x00317068;
                continue;
            }
            0x00317068 => {
                c.cycles += 2;
                c.g[RA][0] = sx(0x00317070);
                c.g[S1][0] = 0u64;
                acall(cx, 0x00319d10, 0x00317070).await?;
                pc = 0x00317070;
                continue;
            }
            0x00317070 => {
                c.cycles += 8;
                c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                c.sw((c.g[S0][0] as u32).wrapping_add(0x4), 0u64);
                c.sw(c.g[S0][0] as u32, c.g[A0][0]);
                c.g[V0][0] = c.lw(c.g[A0][0] as u32);
                c.g[V1][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x28));
                c.g[A1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x2c));
                let t = c.g[A1][0] as u32;
                c.g[RA][0] = sx(0x00317090);
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                acall(cx, t, 0x00317090).await?;
                pc = 0x00317090;
                continue;
            }
            0x00317090 => {
                c.cycles += 2;
                c.g[RA][0] = sx(0x00317098);
                c.g[A0][0] = c.g[S0][0];
                acall(cx, 0x00317328, 0x00317098).await?;
                pc = 0x00317098;
                continue;
            }
            0x00317098 => {
                c.cycles += 5;
                c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x5c));
                c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x28));
                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x2c));
                let t = c.g[V0][0] as u32;
                c.g[RA][0] = sx(0x003170ac);
                c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                acall(cx, t, 0x003170ac).await?;
                pc = 0x003170ac;
                continue;
            }
            0x003170ac => {
                c.cycles += 4;
                c.sw((c.g[S0][0] as u32).wrapping_add(0x2c), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x58), 0u64);
                let t = true;
                c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x5c));
                if t {
                    pc = 0x003171c8;
                    continue;
                }
                pc = 0x003170bc;
                continue;
            }
            0x003170bc => {
                c.cycles += 5;
                c.g[V1][0] = c.lw(c.g[A1][0] as u32);
                c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x20));
                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x24));
                let t = c.g[V0][0] as u32;
                c.g[RA][0] = sx(0x003170d0);
                c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                acall(cx, t, 0x003170d0).await?;
                pc = 0x003170d0;
                continue;
            }
            0x003170d0 => {
                c.cycles += 2;

                if c.g[V0][0] == 0u64 {
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x5c));
                    pc = 0x003171c8;
                    continue;
                }
                pc = 0x003170d8;
                continue;
            }
            0x003170d8 => {
                c.cycles += 2;
                c.g[RA][0] = sx(0x003170e0);
                c.g[A0][0] = c.g[S0][0];
                acall(cx, 0x00317328, 0x003170e0).await?;
                pc = 0x003170e0;
                continue;
            }
            0x003170e0 => {
                c.cycles += 6;
                c.g[A1][0] = c.lw(c.g[S0][0] as u32);
                c.g[V0][0] = c.lw(c.g[A1][0] as u32);
                c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x18));
                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x1c));
                let t = c.g[V1][0] as u32;
                c.g[RA][0] = sx(0x003170f8);
                c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                acall(cx, t, 0x003170f8).await?;
                pc = 0x003170f8;
                continue;
            }
            0x003170f8 => {
                c.cycles += 2;
                c.g[RA][0] = sx(0x00317100);
                c.g[A0][0] = c.g[S0][0];
                acall(cx, 0x00317328, 0x00317100).await?;
                pc = 0x00317100;
                continue;
            }
            0x00317100 => {
                c.cycles += 3;
                c.g[A2][0] = c.lw(c.g[S0][0] as u32);
                let t = c.g[A2][0] == 0u64;
                c.g[A1][0] = 0x3;
                if t {
                    pc = 0x00317120;
                    continue;
                }
                pc = 0x0031710c;
                continue;
            }
            0x0031710c => {
                c.cycles += 5;
                c.g[V0][0] = c.lw(c.g[A2][0] as u32);
                c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x8));
                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                let t = c.g[V1][0] as u32;
                c.g[RA][0] = sx(0x00317120);
                c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                acall(cx, t, 0x00317120).await?;
                pc = 0x00317120;
                continue;
            }
            0x00317120 => {
                c.cycles += 2;
                let t = true;
                c.sw(c.g[S0][0] as u32, 0u64);
                if t {
                    pc = 0x003172f0;
                    continue;
                }
                pc = 0x00317128;
                continue;
            }
            0x00317128 => {
                c.cycles += 4;
                c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x28));
                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x2c));
                let t = c.g[V0][0] as u32;
                c.g[RA][0] = sx(0x00317138);
                c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                acall(cx, t, 0x00317138).await?;
                pc = 0x00317138;
                continue;
            }
            0x00317138 => {
                c.cycles += 2;
                let t = true;
                c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                if t {
                    pc = 0x003171e0;
                    continue;
                }
                pc = 0x00317140;
                continue;
            }
            0x00317140 => {
                c.cycles += 2;

                if c.g[V0][0] == 0u64 {
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x5c));
                    pc = 0x003171c8;
                    continue;
                }
                pc = 0x00317148;
                continue;
            }
            0x00317148 => {
                c.cycles += 4;
                c.g[AT][0] = 0x41200000;
                c.mtc1(1, 12);
                c.g[RA][0] = sx(0x00317158);
                c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x38));
                acall(cx, 0x00317530, 0x00317158).await?;
                pc = 0x00317158;
                continue;
            }
            0x00317158 => {
                c.cycles += 7;
                c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                let t = c.g[V1][0] as u32;
                c.g[RA][0] = sx(0x00317174);
                c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                acall(cx, t, 0x00317174).await?;
                pc = 0x00317174;
                continue;
            }
            0x00317174 => {
                c.cycles += 3;
                c.sw((c.g[S0][0] as u32).wrapping_add(0x58), c.g[S2][0]);
                let t = true;
                c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x5c));
                if t {
                    pc = 0x003171c8;
                    continue;
                }
                pc = 0x00317180;
                continue;
            }
            0x00317180 => {
                c.cycles += 2;
                c.g[RA][0] = sx(0x00317188);
                c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x1));
                acall(cx, 0x00317328, 0x00317188).await?;
                pc = 0x00317188;
                continue;
            }
            0x00317188 => {
                c.cycles += 4;
                c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x20));
                c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[S1][0] as i64)) as u64;

                if c.g[V0][0] != 0u64 {
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x5c));
                    if back_edge_unwinds(c, 0x00317128) {
                        return Ok(());
                    }
                    pc = 0x00317128;
                    continue;
                }
                pc = 0x00317198;
                continue;
            }
            0x00317198 => {
                c.cycles += 9;
                c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1c));
                c.g[A1][0] = c.lw(c.g[S0][0] as u32);
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
                c.sw((c.g[S0][0] as u32).wrapping_add(0x1c), c.g[V1][0]);
                c.g[V0][0] = c.lw(c.g[A1][0] as u32);
                c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x30));
                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x34));
                let t = c.g[V1][0] as u32;
                c.g[RA][0] = sx(0x003171bc);
                c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                acall(cx, t, 0x003171bc).await?;
                pc = 0x003171bc;
                continue;
            }
            0x003171bc => {
                c.cycles += 2;
                c.g[RA][0] = sx(0x003171c4);
                c.g[A0][0] = c.g[S0][0];
                acall(cx, 0x00317328, 0x003171c4).await?;
                pc = 0x003171c4;
                continue;
            }
            0x003171c4 => {
                c.cycles += 1;
                c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x5c));
                pc = 0x003171c8;
                continue;
            }
            0x003171c8 => {
                c.cycles += 4;
                c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x30));
                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x34));
                let t = c.g[V0][0] as u32;
                c.g[RA][0] = sx(0x003171d8);
                c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                acall(cx, t, 0x003171d8).await?;
                pc = 0x003171d8;
                continue;
            }
            0x003171d8 => {
                c.cycles += 2;

                if c.g[V0][0] != 0u64 {
                    c.g[A0][0] = c.g[S0][0];
                    if back_edge_unwinds(c, 0x00317180) {
                        return Ok(());
                    }
                    pc = 0x00317180;
                    continue;
                }
                pc = 0x003171e0;
                continue;
            }
            0x003171e0 => {
                c.cycles += 3;
                c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x34));
                let t = c.g[V0][0] != c.g[S2][0];

                if t {
                    pc = 0x0031721c;
                    continue;
                }
                pc = 0x003171ec;
                continue;
            }
            0x003171ec => {
                c.cycles += 3;
                c.g[V0][0] = ((c.g[S1][0] as i64) < 2i64) as u64;

                if c.g[V0][0] != 0u64 {
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x34));
                    pc = 0x0031721c;
                    continue;
                }
                pc = 0x003171f8;
                continue;
            }
            0x003171f8 => {
                c.cycles += 6;
                c.g[A1][0] = c.lw(c.g[S0][0] as u32);
                c.g[V1][0] = c.lw(c.g[A1][0] as u32);
                c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x38));
                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x3c));
                let t = c.g[V0][0] as u32;
                c.g[RA][0] = sx(0x00317210);
                c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                acall(cx, t, 0x00317210).await?;
                pc = 0x00317210;
                continue;
            }
            0x00317210 => {
                c.cycles += 2;
                let t = c.g[V0][0] != 0u64;

                if t {
                    pc = 0x0031724c;
                    continue;
                }
                pc = 0x00317218;
                continue;
            }
            0x00317218 => {
                c.cycles += 1;
                c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x34));
                pc = 0x0031721c;
                continue;
            }
            0x0031721c => {
                c.cycles += 2;

                if c.g[V0][0] != 0u64 {
                    c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                    pc = 0x003172cc;
                    continue;
                }
                pc = 0x00317224;
                continue;
            }
            0x00317224 => {
                c.cycles += 2;

                if c.g[S1][0] == 0u64 {
                    c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                    pc = 0x003172cc;
                    continue;
                }
                pc = 0x0031722c;
                continue;
            }
            0x0031722c => {
                c.cycles += 6;
                c.g[A1][0] = c.lw(c.g[S0][0] as u32);
                c.g[V1][0] = c.lw(c.g[A1][0] as u32);
                c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x38));
                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x3c));
                let t = c.g[V0][0] as u32;
                c.g[RA][0] = sx(0x00317244);
                c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                acall(cx, t, 0x00317244).await?;
                pc = 0x00317244;
                continue;
            }
            0x00317244 => {
                c.cycles += 2;

                if c.g[V0][0] == 0u64 {
                    c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                    pc = 0x003172cc;
                    continue;
                }
                pc = 0x0031724c;
                continue;
            }
            0x0031724c => {
                c.cycles += 2;
                c.g[RA][0] = sx(0x00317254);
                c.g[A0][0] = c.g[S0][0];
                acall(cx, 0x00317328, 0x00317254).await?;
                pc = 0x00317254;
                continue;
            }
            0x00317254 => {
                c.cycles += 6;
                c.lwc1(3, (c.g[S0][0] as u32).wrapping_add(0x2c));
                c.mtc1(0, 0);
                c.c_lt_s(0, 3);
                let t = !c.fcc();
                c.lwc1(1, (c.g[S0][0] as u32).wrapping_add(0x24));
                if t {
                    pc = 0x003172a8;
                    continue;
                }
                pc = 0x0031726c;
                continue;
            }
            0x0031726c => {
                c.cycles += 15;
                c.lwc1(2, (c.g[S0][0] as u32).wrapping_add(0x30));
                c.lwc1(5, (c.g[S0][0] as u32).wrapping_add(0x10));
                c.cvt_s_w(5, 5);
                c.g[AT][0] = 0x3f800000;
                c.mtc1(1, 0);
                c.mtc1(17, 4);
                c.cvt_s_w(4, 4);
                c.mul_s(3, 2, 3);
                c.sub_s(0, 0, 2);
                c.mul_s(0, 0, 1);
                c.mul_s(0, 0, 5);
                c.div_s(0, 0, 4);
                c.add_s(0, 0, 3);
                let t = true;
                c.swc1(0, (c.g[S0][0] as u32).wrapping_add(0x2c));
                if t {
                    pc = 0x003172c4;
                    continue;
                }
                pc = 0x003172a8;
                continue;
            }
            0x003172a8 => {
                c.cycles += 7;
                c.lwc1(0, (c.g[S0][0] as u32).wrapping_add(0x10));
                c.cvt_s_w(0, 0);
                c.mtc1(17, 2);
                c.cvt_s_w(2, 2);
                c.mul_s(1, 1, 0);
                c.div_s(1, 1, 2);
                c.swc1(1, (c.g[S0][0] as u32).wrapping_add(0x2c));
                pc = 0x003172c4;
                continue;
            }
            0x003172c4 => {
                c.cycles += 2;
                let t = true;
                c.g[S1][0] = 0u64;
                if t {
                    if back_edge_unwinds(c, 0x00316f38) {
                        return Ok(());
                    }
                    pc = 0x00316f38;
                    continue;
                }
                pc = 0x003172cc;
                continue;
            }
            0x003172cc => {
                c.cycles += 5;
                c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x8));
                c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x20));
                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x24));
                let t = c.g[V1][0] as u32;
                c.g[RA][0] = sx(0x003172e0);
                c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                acall(cx, t, 0x003172e0).await?;
                pc = 0x003172e0;
                continue;
            }
            0x003172e0 => {
                c.cycles += 2;
                c.g[RA][0] = sx(0x003172e8);
                c.g[A0][0] = c.g[S0][0];
                acall(cx, 0x00317328, 0x003172e8).await?;
                pc = 0x003172e8;
                continue;
            }
            0x003172e8 => {
                c.cycles += 2;
                let t = true;
                c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                if t {
                    if back_edge_unwinds(c, 0x00316f3c) {
                        return Ok(());
                    }
                    pc = 0x00316f3c;
                    continue;
                }
                pc = 0x003172f0;
                continue;
            }
            0x003172f0 => {
                c.cycles += 6;
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
                c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x20));
                c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x10));
                c.g[RA][0] = c.ld(c.g[SP][0] as u32);
                let t = c.g[RA][0] as u32;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
                c.pc = t;
                return Ok(());
            }
            _ => {
                c.jump_out(pc, 0x00316f00, 0x00317308);
                return Ok(());
            }
        }
    }
    Ok(())
}

use crate::game::bx::memblockman::{
    virtual_call, EXEC_FRAME_SEMA, EXEC_POST_WAIT_SLOT, EXEC_PRE_WAIT_SLOT, EXEC_VT, EXEC_WAITING,
    POLL_SEMA,
};

/// `call_ptr` for the main thread's chain: the jobs of this file run for their addresses.
pub(crate) async fn acall(cx: &mut Ctx, target: u32, ret: u32) -> Flow {
    let c = unsafe { &mut *cx.raw() };
    c.g[RA][0] = sx(ret);
    c.pc = target;
    match target {
        0x0031_af80 => Box::pin(ssx_main_job(cx)).await?,
        0x0031_6d60 => Box::pin(app_run_main_loop_job(cx)).await?,
        0x0031_6f00 => Box::pin(app_run_module_loop_job(cx)).await?,
        0x0031_aa58 => Box::pin(wait_frame_job(cx)).await?,
        _ => return call_ptr(c, target, ret),
    }
    returned(unsafe { &*cx.raw() }, ret)
}

/// `WaitSema(id)` for a job: poll the semaphore (`PollSema` takes a count when there is
/// one) and give the frame driver the machine back until there is.
async fn wait_sema(cx: &mut Ctx, id: u32) -> Flow {
    loop {
        let c = unsafe { &mut *cx.raw() };
        c.g[A0][0] = sx(id);
        call_ptr(c, POLL_SEMA, 0x0031_aa98)?;
        if c.g[V0][0] as u32 == id {
            return Ok(());
        }
        cx.yield_now().await;
    }
}

/// `PS2ExecMan_WaitFrame` (0x31aa58) as a job: mark the manager waiting, run the
/// pre-wait hook, wait for the frame semaphore (the VSync task signals it), clear
/// the flag, drain the semaphore, run the post-wait hook.
pub(crate) async fn wait_frame_job(cx: &mut Ctx) -> Flow {
    let c = unsafe { &mut *cx.raw() };
    c.cycles += 14;
    let frame = Frame::open(c, 0x20);
    c.g[V0][0] = 1;
    frame.save(c, S0, 0x10);
    frame.save_ra(c, 0);
    c.g[S0][0] = c.g[A0][0];
    let this = r32(c, S0);
    Addr(this.wrapping_add(EXEC_WAITING)).sw(c, 1);
    virtual_call(c, EXEC_PRE_WAIT_SLOT, 0x0031_aa84)?;
    let sema = Addr(this.wrapping_add(EXEC_FRAME_SEMA)).lw(c) as u32;
    wait_sema(cx, sema).await?;
    let c = unsafe { &mut *cx.raw() };
    Addr(this.wrapping_add(EXEC_WAITING)).sw(c, 0);
    loop {
        c.cycles += 5;
        c.g[A0][0] = Addr(this.wrapping_add(EXEC_FRAME_SEMA)).lw(c);
        call_ptr(c, POLL_SEMA, 0x0031_aa98)?;
        c.g[V1][0] = Addr(this.wrapping_add(EXEC_FRAME_SEMA)).lw(c);
        if c.g[V0][0] != c.g[V1][0] {
            break;
        }
    }
    c.cycles += 9;
    c.g[V0][0] = Addr(this.wrapping_add(EXEC_VT)).lw(c);
    let vt = r32(c, V0);
    c.g[A0][0] = Addr(vt.wrapping_add(EXEC_POST_WAIT_SLOT)).lh(c);
    c.g[V1][0] = Addr(vt.wrapping_add(EXEC_POST_WAIT_SLOT + 4)).lw(c);
    let method = r32(c, V1);
    c.g[A0][0] = sx(this.wrapping_add(r32(c, A0)));
    call_ptr(c, method, 0x0031_aab8)?;
    let frame = Frame { size: 0x20 };
    frame.restore(c, S0, 0x10);
    frame.restore_ra(c, 0);
    frame.close(c);
    Ok(())
}

/// The main thread (crt0's entry) as a registered job (`NATIVE_JOBS`).
pub fn main_native(
    mut cx: Ctx,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()>>> {
    Box::pin(async move {
        if crt_entry_job(&mut cx).await.is_err() {
            let c = cx.cpu();
            let pc = c.pc;
            (c.hooks.fatal)(c, pc, "main thread job unwound");
        }
    })
}
