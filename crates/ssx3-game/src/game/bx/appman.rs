//! `src/bx/appman.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::Callee;

use crate::events::back_edge_unwinds;

use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (0x0031_6d60, app_run_main_loop, "App_Run_MainLoop"),
    (0x0031_6f00, app_run_module_loop, "App_RunModuleLoop"),
];

// ---------------------------------------------------------------- app / exec man

// ---------------------------------------------------------------------------
// App and strings (s10).

// ------------------------------------------------ PS2ExecMan_InvokeCallback

// ---------------------------------------------------------------------------
// 0x00317328 App_InvokeExecCallback

// ---------------------------------------------------------------------------
// App_VSyncCallback (0x317500, appman.cpp)

/// `App_RunModuleLoop` (0x00316f00): the application main loop, a resumable dispatcher: the whole generated
/// `match pc` is kept (every register, cycle and call), calls go through `call_ptr` / `Callee`, so the
/// function also resumes natively at any block head after an unwound callee or event.
pub fn app_run_module_loop(c: &mut Cpu) {
    guest(c, |c| {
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
                    call_ptr(c, t, 0x00316f34)?;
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
                    call_ptr(c, t, 0x00316f50)?;
                    pc = 0x00316f50;
                    continue;
                }
                0x00316f50 => {
                    c.cycles += 2;
                    c.g[RA][0] = sx(0x00316f58);
                    c.g[A0][0] = 0u64;
                    call_ptr(c, 0x003e5928, 0x00316f58)?;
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
                    call_ptr(c, t, 0x00316f70)?;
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
                    call_ptr(c, t, 0x00316fc4)?;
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
                    Callee {
                        addr: 0x00317600,
                        f: ee::s10::App_LoadProgressComplete,
                    }
                    .call(c, 0x00316fdc)?;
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
                    Callee {
                        addr: 0x003175a0,
                        f: ee::s10::App_LoadProgressUpdate,
                    }
                    .call(c, 0x00316fec)?;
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
                    call_ptr(c, t, 0x0031700c)?;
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
                    Callee {
                        addr: 0x00317328,
                        f: ee::s10::App_InvokeExecCallback,
                    }
                    .call(c, 0x0031701c)?;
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
                    call_ptr(c, t, 0x00317034)?;
                    pc = 0x00317034;
                    continue;
                }
                0x00317034 => {
                    c.cycles += 2;
                    c.g[RA][0] = sx(0x0031703c);
                    c.g[A0][0] = c.g[S0][0];
                    Callee {
                        addr: 0x00317328,
                        f: ee::s10::App_InvokeExecCallback,
                    }
                    .call(c, 0x0031703c)?;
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
                    call_ptr(c, t, 0x0031705c)?;
                    pc = 0x0031705c;
                    continue;
                }
                0x0031705c => {
                    c.cycles += 3;
                    c.g[A1][0] = 0x1;
                    c.g[RA][0] = sx(0x00317068);
                    c.g[A0][0] = 0x1;
                    Callee {
                        addr: 0x00319d18,
                        f: ee::s10::MEM_FrameCheckStub_ReturnZero,
                    }
                    .call(c, 0x00317068)?;
                    pc = 0x00317068;
                    continue;
                }
                0x00317068 => {
                    c.cycles += 2;
                    c.g[RA][0] = sx(0x00317070);
                    c.g[S1][0] = 0u64;
                    Callee {
                        addr: 0x00319d10,
                        f: ee::s10::MEM_FrameBeginStub,
                    }
                    .call(c, 0x00317070)?;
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
                    call_ptr(c, t, 0x00317090)?;
                    pc = 0x00317090;
                    continue;
                }
                0x00317090 => {
                    c.cycles += 2;
                    c.g[RA][0] = sx(0x00317098);
                    c.g[A0][0] = c.g[S0][0];
                    Callee {
                        addr: 0x00317328,
                        f: ee::s10::App_InvokeExecCallback,
                    }
                    .call(c, 0x00317098)?;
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
                    call_ptr(c, t, 0x003170ac)?;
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
                    call_ptr(c, t, 0x003170d0)?;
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
                    Callee {
                        addr: 0x00317328,
                        f: ee::s10::App_InvokeExecCallback,
                    }
                    .call(c, 0x003170e0)?;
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
                    call_ptr(c, t, 0x003170f8)?;
                    pc = 0x003170f8;
                    continue;
                }
                0x003170f8 => {
                    c.cycles += 2;
                    c.g[RA][0] = sx(0x00317100);
                    c.g[A0][0] = c.g[S0][0];
                    Callee {
                        addr: 0x00317328,
                        f: ee::s10::App_InvokeExecCallback,
                    }
                    .call(c, 0x00317100)?;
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
                    call_ptr(c, t, 0x00317120)?;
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
                    call_ptr(c, t, 0x00317138)?;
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
                    Callee {
                        addr: 0x00317530,
                        f: ee::s10::App_LoadProgressInit,
                    }
                    .call(c, 0x00317158)?;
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
                    call_ptr(c, t, 0x00317174)?;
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
                    Callee {
                        addr: 0x00317328,
                        f: ee::s10::App_InvokeExecCallback,
                    }
                    .call(c, 0x00317188)?;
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
                    call_ptr(c, t, 0x003171bc)?;
                    pc = 0x003171bc;
                    continue;
                }
                0x003171bc => {
                    c.cycles += 2;
                    c.g[RA][0] = sx(0x003171c4);
                    c.g[A0][0] = c.g[S0][0];
                    Callee {
                        addr: 0x00317328,
                        f: ee::s10::App_InvokeExecCallback,
                    }
                    .call(c, 0x003171c4)?;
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
                    call_ptr(c, t, 0x003171d8)?;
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
                    call_ptr(c, t, 0x00317210)?;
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
                    call_ptr(c, t, 0x00317244)?;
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
                    Callee {
                        addr: 0x00317328,
                        f: ee::s10::App_InvokeExecCallback,
                    }
                    .call(c, 0x00317254)?;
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
                    call_ptr(c, t, 0x003172e0)?;
                    pc = 0x003172e0;
                    continue;
                }
                0x003172e0 => {
                    c.cycles += 2;
                    c.g[RA][0] = sx(0x003172e8);
                    c.g[A0][0] = c.g[S0][0];
                    Callee {
                        addr: 0x00317328,
                        f: ee::s10::App_InvokeExecCallback,
                    }
                    .call(c, 0x003172e8)?;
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
    });
}

/// `int App_Run_MainLoop(App *self, Exec *exec, a2, a3)` (0x00316d60): runs the
/// whole application: sets the frame time (1/60) and the tick count (60), calls
/// the exec's setup methods, loops the exec's frame methods (with
/// `EATimer_ServiceCallbacks(0)`, `App_InvokeExecCallback`) until its done
/// method says stop, runs the next module through `App_RunModuleLoop` and shuts
/// the exec down. A `match pc` body: every resume point of the generated
/// function is an arm, so a thread that unwound inside a callee continues here.
pub fn app_run_main_loop(c: &mut Cpu) {
    guest(c, |c| {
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
                    call_ptr(c, t, 0x00316db0)?;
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
                    call_ptr(c, t, 0x00316dcc)?;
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
                    call_ptr(c, t, 0x00316de8)?;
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
                    call_ptr(c, t, 0x00316e04)?;
                    pc = 0x00316e04;
                    continue;
                }
                0x00316e04 => {
                    c.cycles += 2;
                    c.g[RA][0] = sx(0x00316e0c);
                    c.g[A0][0] = 0u64;
                    call_ptr(c, 0x003e5928, 0x00316e0c)?;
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
                    call_ptr(c, t, 0x00316e24)?;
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
                    call_ptr(c, t, 0x00316e3c)?;
                    pc = 0x00316e3c;
                    continue;
                }
                0x00316e3c => {
                    c.cycles += 2;
                    c.g[RA][0] = sx(0x00316e44);
                    c.g[A0][0] = c.g[S2][0];
                    Callee {
                        addr: 0x00317328,
                        f: ee::s10::App_InvokeExecCallback,
                    }
                    .call(c, 0x00316e44)?;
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
                    call_ptr(c, t, 0x00316e5c)?;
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
                    call_ptr(c, t, 0x00316e84)?;
                    pc = 0x00316e84;
                    continue;
                }
                0x00316e84 => {
                    c.cycles += 3;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x58), 0u64);
                    c.g[RA][0] = sx(0x00316e90);
                    c.g[A0][0] = c.g[S2][0];
                    Callee {
                        addr: 0x00316f00,
                        f: ee::s10::App_RunModuleLoop,
                    }
                    .call(c, 0x00316e90)?;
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
                    call_ptr(c, t, 0x00316ea4)?;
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
                    call_ptr(c, t, 0x00316ebc)?;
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
                    call_ptr(c, t, 0x00316edc)?;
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
    });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    // ------------------------------------------------------------------
    // App and strings.

    // ------------------------------------------------ PS2ExecMan_InvokeCallback

    // -- 0x00317328 App_InvokeExecCallback -------------------------------------

    use crate::difftest::fakes;

    use crate::difftest::RA as TEST_RA;
    use crate::difftest::SP as TEST_SP;
    pub(crate) use crate::game::render::particle::tests::oc1482_app_setup;

    pub(crate) use crate::game::seg::seg_1fbe38::tests::oc1601_install;
    pub(crate) use crate::game::seg::seg_1fbe38::tests::oc1601_machine;

    /// `App_RunModuleLoop` (0x316f00): the application main loop (execution
    /// manager tick, load state machine, fixed-step module updates, frame
    /// rate smoothing). A resumable dispatcher: the whole `match pc` is kept.
    #[test]
    fn app_run_module_loop_matches() {
        fakes::covered(
            ee::s10::f_00316f00__generated,
            app_run_module_loop,
            300,
            &|c, seed| oc1482_app_setup(c, seed),
        );
    }

    /// A vtable slot `{delta: i16, fn}` at `vt + off` whose function is the
    /// `i`-th fake method.
    pub(crate) fn oc1601_slot(c: &mut Cpu, r: &mut Rng, vt: u32, off: u32, i: u32) {
        c.bus
            .write16(vt + off, (r.next_u32() as i16 as i32 & !3) as u16);
        c.bus.write32(vt + off + 4, fakes::FAKE + 0x10 * i);
    }

    /// Every resume point of `App_Run_MainLoop` (the start, the return address
    /// of each call and the loop head).
    pub(crate) const MAIN_LOOP_ENTRIES: [u32; 19] = [
        0x0031_6d60,
        0x0031_6db0,
        0x0031_6dcc,
        0x0031_6de8,
        0x0031_6df0,
        0x0031_6e04,
        0x0031_6e0c,
        0x0031_6e24,
        0x0031_6e3c,
        0x0031_6e44,
        0x0031_6e48,
        0x0031_6e5c,
        0x0031_6e64,
        0x0031_6e84,
        0x0031_6e90,
        0x0031_6ea4,
        0x0031_6ebc,
        0x0031_6ec8,
        0x0031_6edc,
    ];

    /// `App_Run_MainLoop` from the start and from every resume entry: the
    /// exec's vtable calls (fake methods), the gated `EATimer_ServiceCallbacks`,
    /// `App_InvokeExecCallback` and `App_RunModuleLoop`, the done-check loop
    /// (entered with `v0 == 0`), a null exec at the final shutdown, and unwinds.
    #[test]
    fn app_run_main_loop_matches() {
        oc1601_install();
        fakes::check_reaching(
            ee::s10::f_00316d60__generated,
            app_run_main_loop,
            380,
            &[
                0x0031_6db0,
                0x0031_6dcc,
                0x0031_6de8,
                0x0031_6e04,
                0x0031_6e0c,
                0x0031_6e24,
                0x0031_6e3c,
                0x0031_6e44,
                0x0031_6e5c,
                0x0031_6e84,
                0x0031_6e90,
                0x0031_6ea4,
                0x0031_6ebc,
                0x0031_6edc,
            ],
            &|c, seed| {
                let mut r = oc1601_machine(c, seed, 0x0031_6d60, 4);
                let entry = MAIN_LOOP_ENTRIES[(seed % 19) as usize];
                let (selfp, exec, vte, vt2, next, vtn) = (
                    DATA + 0x1000,
                    DATA + 0x2000,
                    DATA + 0x2400,
                    DATA + 0x2800,
                    DATA + 0x4000,
                    DATA + 0x4400,
                );
                c.bus.write32(selfp + 4, next);
                let null_exec = entry == 0x0031_6ebc && seed % 3 == 0;
                c.bus.write32(selfp + 8, if null_exec { 0 } else { exec });
                c.bus.write32(selfp + 0x5c, vt2);
                c.bus.write32(exec + 8, vte);
                c.bus.write32(next, vtn);
                for (i, off) in [0x10u32, 0x48, 0x58, 0x60, 0x20, 0x50, 0x18, 0x08]
                    .into_iter()
                    .enumerate()
                {
                    oc1601_slot(c, &mut r, vte, off, i as u32);
                }
                oc1601_slot(c, &mut r, vt2, 0x18, 8);
                oc1601_slot(c, &mut r, vt2, 0x20, 9);
                oc1601_slot(c, &mut r, vtn, 0x28, 10);
                let fl = r.f32(1.0);
                c.bus.write32(GAME_GP.wrapping_sub(0x2ef8), fl);
                c.g[A0][0] = selfp as u64;
                c.g[A1][0] = exec as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
                if entry != 0x0031_6d60 {
                    c.g[S2][0] = selfp as u64;
                    c.g[S1][0] = r.next_u32() as u64;
                    c.g[S0][0] = r.next_u32() as u64;
                    c.g[V0][0] = if seed % 2 == 0 {
                        0
                    } else {
                        r.next_u32() as u64
                    };
                    if entry == 0x0031_6ec8 {
                        c.g[A2][0] = exec as u64;
                        c.g[A1][0] = 3;
                    }
                    c.bus.write64(TEST_SP, TEST_RA as u64);
                }
                c.pc = entry;
            },
        );
    }
}
