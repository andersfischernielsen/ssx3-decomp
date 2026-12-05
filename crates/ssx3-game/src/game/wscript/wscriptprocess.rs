//! `src/wscript/wscriptprocess.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::call_ptr;
use crate::call::guest;
use crate::events::deliver_event_here;
use crate::events::event_due;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees (generated shard functions, reached through their override slots).

pub(crate) mod callee {

    // Script engine (shard 10).
}

// ---------------------------------------------------------------------------
// WScript processes.

// ---------------------------------------------------------------------------
// Script and rider helpers.

// ---------------------------------------------------------------------------
// WScriptMan_DeleteAllProcesses.

// ---------------------------------------------------------------------------
// WScript tasks.

// ---------------------------------------------------------------------------
// Script processes.

// ---------------------------------------------------------------------------
// Script engine.

// ---------------------------------------------------------------------------
// Script process.

// ---------------------------------------------------------------------------
// Script manager.

// ---------------------------------------------------------------------------
// `WScriptProcess_dtor` (0x00307738).
//
// `void WScriptProcess::~WScriptProcess(WScriptProcess* self, int flags)`:
// destroy the element array, release the script object and optionally delete
// the process.

// ---------------------------------------------------------------------------
// `WScriptProcess_v04` (0x00307c40).
//
// `void WScriptProcess::v04(WScriptProcess* self)`: (re)initialise the
// process's element storage and run its entry function.

pub fn w_script_process_v04(c: &mut Cpu) {
    guest(c, |c| {
        'b_307c68: {
            c.cycles += 7;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x20));
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x10));
            c.sd(c.g[SP][0] as u32, c.g[RA][0]);
            c.g[S0][0] = c.g[A0][0];
            c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1c));
            if c.g[A0][0] == 0u64 {
                c.g[A1][0] = 0x490000;
                break 'b_307c68;
            } else {
                c.cycles += 3;
                c.g[RA][0] = sx(0x00307c64);
                c.g[A1][0] = 0x3;
                call_ptr(c, 0x00224df0, 0x00307c64)?;
                c.g[A1][0] = 0x490000;
                break 'b_307c68;
            }
        }
        'b_307cac: {
            c.cycles += 14;
            c.g[A2][0] = 0x20000000;
            c.g[A0][0] = 0x4;
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x6778));
            c.g[RA][0] = sx(0x00307c7c);
            c.g[A3][0] = 0u64;
            call_ptr(c, 0x00317d70, 0x00307c7c)?;
            c.g[A0][0] = c.g[V0][0];
            c.g[RA][0] = sx(0x00307c88);
            c.g[A1][0] = 0x8;
            call_ptr(c, 0x00224da0, 0x00307c88)?;
            c.g[V1][0] = 0x1;
            c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x28));
            c.sw((c.g[S0][0] as u32).wrapping_add(0x1c), c.g[V0][0]);
            c.sw(c.g[S0][0] as u32, c.g[V1][0]);
            let t = c.g[A2][0] == 0u64;
            c.sw((c.g[S0][0] as u32).wrapping_add(0x8), 0u64);
            if t {
                break 'b_307cac;
            } else {
                c.cycles += 3;
                c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                c.g[RA][0] = sx(0x00307cac);
                c.g[A1][0] = c.g[S0][0];
                call_ptr(c, 0x0030ac98, 0x00307cac)?;
                break 'b_307cac;
            }
        }
        'b_307cf4: {
            c.cycles += 8;
            c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
            c.g[RA][0] = sx(0x00307cb8);
            c.g[A1][0] = c.g[S0][0];
            call_ptr(c, 0x00309a60, 0x00307cb8)?;
            c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
            c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
            c.g[V0][0] = ((c.g[A1][0] as i64) < (c.g[V0][0] as i64)) as u64;
            if c.g[V0][0] == 0u64 {
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x10));
                break 'b_307cf4;
            } else {
                c.cycles += 10;
                c.g[A0][0] = 0x44;
                c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x14));
                c.mult(0, 4, 5, 4);
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x40));
                c.g[V1][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x20));
                c.g[A1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x24));
                let t = c.g[A1][0] as u32;
                c.g[RA][0] = sx(0x00307cf0);
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                call_ptr(c, t, 0x00307cf0)?;
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x10));
                break 'b_307cf4;
            }
        }
        c.cycles += 3;
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
        c.pc = t;
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// WScriptProcess_SaveState (0x0000308038).

// ---------------------------------------------------------------------------
// WScriptMan_Restart (0x0000309030).

pub(crate) mod wscript_pending {}

// ---------------------------------------------------------------------------
// WScriptMan_Update (0x309270)

pub(crate) mod wscript_callee {}

/// `WScriptProcess_DispatchEvent` (0x003078c0): the normal entry, converted from the generated body
/// (a `match pc` / labelled-block body: every register, cycle and call kept).
/// Any other `pc` (a resume after an unwound callee or event) runs the
/// generated body (at install: its `__generated` alias).
pub fn wscript_process_dispatch_event(c: &mut Cpu) {
    if c.pc != 0x003078c0 {
        return wscript_process_dispatch_event_resume(c);
    }
    guest(c, |c| {
        'b_3079c8: {
            'b_3079c4: {
                c.cycles += 7;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x20));
                c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x10));
                c.sd(c.g[SP][0] as u32, c.g[RA][0]);
                c.g[V1][0] = c.lhu(c.g[A1][0] as u32);
                c.g[V0][0] = (c.g[V1][0] < 0xau64) as u64;
                let t = c.g[V0][0] == 0u64;
                c.g[S0][0] = c.g[A0][0];
                if t {
                    break 'b_3079c4;
                } else {
                    'b_3079b0: {
                        'b_3079a0: {
                            'b_307994: {
                                'b_307984: {
                                    'b_307974: {
                                        'b_307964: {
                                            'b_307954: {
                                                'b_307928: {
                                                    'b_307918: {
                                                        'b_307908: {
                                                            c.cycles += 7;
                                                            c.g[V0][0] = 0x490000;
                                                            c.g[V1][0] =
                                                                sx((c.g[V1][0] as u32) << 2);
                                                            c.g[V0][0] = sx((c.g[V0][0] as u32)
                                                                .wrapping_sub(0x67a0));
                                                            c.g[V1][0] = sx((c.g[V1][0] as u32)
                                                                .wrapping_add(c.g[V0][0] as u32));
                                                            c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                                                            let t = c.g[A0][0] as u32;
                                                            match t {
                                                                0x003078f8 => {
                                                                    c.cycles += 4;
                                                                    c.g[V0][0] = c
                                                                        .lw((c.g[S0][0] as u32)
                                                                            .wrapping_add(0x5c));
                                                                    c.g[A0][0] = c
                                                                        .lh((c.g[V0][0] as u32)
                                                                            .wrapping_add(0x38));
                                                                    let t = true;
                                                                    c.g[V1][0] = c
                                                                        .lw((c.g[V0][0] as u32)
                                                                            .wrapping_add(0x3c));
                                                                    if t {
                                                                        break 'b_3079a0;
                                                                    } else {
                                                                        break 'b_307908;
                                                                    }
                                                                }
                                                                0x00307908 => {
                                                                    break 'b_307908;
                                                                }
                                                                0x00307918 => {
                                                                    break 'b_307918;
                                                                }
                                                                0x00307928 => {
                                                                    break 'b_307928;
                                                                }
                                                                0x00307954 => {
                                                                    break 'b_307954;
                                                                }
                                                                0x00307964 => {
                                                                    break 'b_307964;
                                                                }
                                                                0x00307974 => {
                                                                    break 'b_307974;
                                                                }
                                                                0x00307984 => {
                                                                    break 'b_307984;
                                                                }
                                                                0x00307994 => {
                                                                    break 'b_307994;
                                                                }
                                                                0x003079b0 => {
                                                                    break 'b_3079b0;
                                                                }
                                                                _ => {
                                                                    c.jump_out(
                                                                        t, 0x003078c0, 0x003079d4,
                                                                    );
                                                                    return Ok(());
                                                                }
                                                            }
                                                        }
                                                        c.cycles += 4;
                                                        c.g[V0][0] = c
                                                            .lw((c.g[S0][0] as u32)
                                                                .wrapping_add(0x5c));
                                                        c.g[A0][0] = c
                                                            .lh((c.g[V0][0] as u32)
                                                                .wrapping_add(0x40));
                                                        let t = true;
                                                        c.g[V1][0] = c
                                                            .lw((c.g[V0][0] as u32)
                                                                .wrapping_add(0x44));
                                                        if t {
                                                            break 'b_3079a0;
                                                        } else {
                                                            break 'b_307918;
                                                        }
                                                    }
                                                    c.cycles += 4;
                                                    c.g[V0][0] = c
                                                        .lw((c.g[S0][0] as u32).wrapping_add(0x5c));
                                                    c.g[A0][0] = c
                                                        .lh((c.g[V0][0] as u32).wrapping_add(0x48));
                                                    let t = true;
                                                    c.g[V1][0] = c
                                                        .lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                                                    if t {
                                                        break 'b_3079a0;
                                                    } else {
                                                        break 'b_307928;
                                                    }
                                                }
                                                c.cycles += 11;
                                                c.g[A0][0] =
                                                    c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                                                c.g[V0][0] =
                                                    sx((c.g[A1][0] as u32).wrapping_add(0x4));
                                                c.sw(
                                                    (c.g[A0][0] as u32).wrapping_add(0x29c),
                                                    c.g[V0][0],
                                                );
                                                c.g[V1][0] =
                                                    c.lw((c.g[S0][0] as u32).wrapping_add(0x5c));
                                                c.g[A0][0] =
                                                    c.lh((c.g[V1][0] as u32).wrapping_add(0x50));
                                                c.g[A1][0] =
                                                    c.lw((c.g[V1][0] as u32).wrapping_add(0x54));
                                                let t = c.g[A1][0] as u32;
                                                c.g[RA][0] = sx(0x00307948);
                                                c.g[A0][0] = sx((c.g[S0][0] as u32)
                                                    .wrapping_add(c.g[A0][0] as u32));
                                                call_ptr(c, t, 0x00307948)?;
                                                c.g[V0][0] =
                                                    c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                                                let t = true;
                                                c.sw((c.g[V0][0] as u32).wrapping_add(0x29c), 0u64);
                                                if t {
                                                    break 'b_3079c4;
                                                } else {
                                                    break 'b_307954;
                                                }
                                            }
                                            c.cycles += 4;
                                            c.g[V0][0] =
                                                c.lw((c.g[S0][0] as u32).wrapping_add(0x5c));
                                            c.g[A0][0] =
                                                c.lh((c.g[V0][0] as u32).wrapping_add(0x58));
                                            let t = true;
                                            c.g[V1][0] =
                                                c.lw((c.g[V0][0] as u32).wrapping_add(0x5c));
                                            if t {
                                                break 'b_3079a0;
                                            } else {
                                                break 'b_307964;
                                            }
                                        }
                                        c.cycles += 4;
                                        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x5c));
                                        c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x60));
                                        let t = true;
                                        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x64));
                                        if t {
                                            break 'b_3079a0;
                                        } else {
                                            break 'b_307974;
                                        }
                                    }
                                    c.cycles += 4;
                                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x5c));
                                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x68));
                                    let t = true;
                                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x6c));
                                    if t {
                                        break 'b_3079a0;
                                    } else {
                                        break 'b_307984;
                                    }
                                }
                                c.cycles += 4;
                                c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x5c));
                                c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x70));
                                let t = true;
                                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x74));
                                if t {
                                    break 'b_3079a0;
                                } else {
                                    break 'b_307994;
                                }
                            }
                            c.cycles += 3;
                            c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x5c));
                            c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x78));
                            c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x7c));
                            break 'b_3079a0;
                        }
                        c.cycles += 4;
                        let t = c.g[V1][0] as u32;
                        c.g[RA][0] = sx(0x003079a8);
                        c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                        call_ptr(c, t, 0x003079a8)?;
                        let t = true;
                        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x10));
                        if t {
                            break 'b_3079c8;
                        } else {
                            break 'b_3079b0;
                        }
                    }
                    c.cycles += 5;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x5c));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x80));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x84));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x003079c4);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x003079c4)?;
                    break 'b_3079c4;
                }
            }
            c.cycles += 1;
            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x10));
            break 'b_3079c8;
        }
        c.cycles += 3;
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
        c.pc = t;
        return Ok(());
    });
}

/// Native resume of `wscript_process_dispatch_event` (converted from the `entries` body): any entry
/// other than 0x003078c0, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn wscript_process_dispatch_event_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x003078c0 => {
                    c.cycles += 7;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x20));
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.sd(c.g[SP][0] as u32, c.g[RA][0]);
                    c.g[V1][0] = c.lhu(c.g[A1][0] as u32);
                    c.g[V0][0] = (c.g[V1][0] < 0xau64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[S0][0] = c.g[A0][0];
                    if t {
                        pc = 0x003079c4;
                        continue;
                    }
                    pc = 0x003078dc;
                    continue;
                }
                0x003078dc => {
                    c.cycles += 7;
                    c.g[V0][0] = 0x490000;
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x67a0));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[A0][0] as u32;

                    pc = t;
                    continue;
                }
                0x003078f8 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x5c));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x38));
                    let t = true;
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x3c));
                    if t {
                        pc = 0x003079a0;
                        continue;
                    }
                    pc = 0x00307908;
                    continue;
                }
                0x00307908 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x5c));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x40));
                    let t = true;
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x44));
                    if t {
                        pc = 0x003079a0;
                        continue;
                    }
                    pc = 0x00307918;
                    continue;
                }
                0x00307918 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x5c));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                    let t = true;
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                    if t {
                        pc = 0x003079a0;
                        continue;
                    }
                    pc = 0x00307928;
                    continue;
                }
                0x00307928 => {
                    c.cycles += 11;
                    c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(0x4));
                    c.sw((c.g[A0][0] as u32).wrapping_add(0x29c), c.g[V0][0]);
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x5c));
                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x50));
                    c.g[A1][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x54));
                    let t = c.g[A1][0] as u32;
                    c.g[RA][0] = sx(0x00307948);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x00307948)?;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    let t = true;
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x29c), 0u64);
                    if t {
                        pc = 0x003079c4;
                        continue;
                    }
                    pc = 0x00307954;
                    continue;
                }
                0x00307954 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x5c));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x58));
                    let t = true;
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x5c));
                    if t {
                        pc = 0x003079a0;
                        continue;
                    }
                    pc = 0x00307964;
                    continue;
                }
                0x00307964 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x5c));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x60));
                    let t = true;
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x64));
                    if t {
                        pc = 0x003079a0;
                        continue;
                    }
                    pc = 0x00307974;
                    continue;
                }
                0x00307974 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x5c));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x68));
                    let t = true;
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x6c));
                    if t {
                        pc = 0x003079a0;
                        continue;
                    }
                    pc = 0x00307984;
                    continue;
                }
                0x00307984 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x5c));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x70));
                    let t = true;
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x74));
                    if t {
                        pc = 0x003079a0;
                        continue;
                    }
                    pc = 0x00307994;
                    continue;
                }
                0x00307994 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x5c));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x78));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x7c));
                    pc = 0x003079a0;
                    continue;
                }
                0x003079a0 => {
                    c.cycles += 4;
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x003079a8);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x003079a8)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x10));
                    if t {
                        pc = 0x003079c8;
                        continue;
                    }
                    pc = 0x003079b0;
                    continue;
                }
                0x003079b0 => {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x5c));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x80));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x84));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x003079c4);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x003079c4)?;
                    pc = 0x003079c4;
                    continue;
                }
                0x003079c4 => {
                    c.cycles += 1;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x10));
                    pc = 0x003079c8;
                    continue;
                }
                0x003079c8 => {
                    c.cycles += 3;
                    c.g[RA][0] = c.ld(c.g[SP][0] as u32);
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x003078c0, 0x003079d4);
                    return Ok(());
                }
            }
        }
    });
}

/// `WScriptTask_HandleEvent` (0x003083a0): the normal entry, converted from the generated body
/// (a `match pc` / labelled-block body: every register, cycle and call kept).
/// Any other `pc` (a resume after an unwound callee or event) runs the
/// generated body (at install: its `__generated` alias).
pub fn wscript_task_handle_event(c: &mut Cpu) {
    if c.pc != 0x003083a0 {
        return wscript_task_handle_event_resume(c);
    }
    guest(c, |c| 'l_3083a0: loop {
        'b_3084c0: {
            c.cycles += 8;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x20));
            c.g[V0][0] = 0x2;
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x10));
            c.sd(c.g[SP][0] as u32, c.g[RA][0]);
            c.g[S0][0] = c.g[A0][0];
            c.g[V1][0] = c.lw(c.g[S0][0] as u32);
            if c.g[V1][0] != c.g[V0][0] {
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x10));
                break 'b_3084c0;
            } else {
                'b_3084bc: {
                    c.cycles += 4;
                    c.g[V1][0] = c.lhu(c.g[A1][0] as u32);
                    c.g[V0][0] = (c.g[V1][0] < 0xau64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x490000;
                    if t {
                        break 'b_3084bc;
                    } else {
                        'b_3084a8: {
                            'b_308498: {
                                'b_30848c: {
                                    'b_30847c: {
                                        'b_30846c: {
                                            'b_30845c: {
                                                'b_30844c: {
                                                    'b_308418: {
                                                        'b_308408: {
                                                            'b_3083f8: {
                                                                c.cycles += 6;
                                                                c.g[V1][0] =
                                                                    sx((c.g[V1][0] as u32) << 2);
                                                                c.g[V0][0] = sx((c.g[V0][0]
                                                                    as u32)
                                                                    .wrapping_sub(0x6760));
                                                                c.g[V1][0] = sx((c.g[V1][0]
                                                                    as u32)
                                                                    .wrapping_add(
                                                                        c.g[V0][0] as u32,
                                                                    ));
                                                                c.g[A0][0] =
                                                                    c.lw(c.g[V1][0] as u32);
                                                                let t = c.g[A0][0] as u32;
                                                                match t {
                                                                    0x003083a0 => {
                                                                        if event_due(c) {
                                                                            deliver_event_here(
                                                                                c, 0x003083a0,
                                                                            );
                                                                        }
                                                                        continue 'l_3083a0;
                                                                    }
                                                                    0x003083e8 => {
                                                                        c.cycles += 4;
                                                                        c.g[V0][0] = c.lw((c.g[S0]
                                                                            [0]
                                                                            as u32)
                                                                            .wrapping_add(0x40));
                                                                        c.g[A0][0] = c.lh((c.g[V0]
                                                                            [0]
                                                                            as u32)
                                                                            .wrapping_add(0x38));
                                                                        let t = true;
                                                                        c.g[V1][0] = c.lw((c.g[V0]
                                                                            [0]
                                                                            as u32)
                                                                            .wrapping_add(0x3c));
                                                                        if t {
                                                                            break 'b_308498;
                                                                        } else {
                                                                            break 'b_3083f8;
                                                                        }
                                                                    }
                                                                    0x003083f8 => {
                                                                        break 'b_3083f8;
                                                                    }
                                                                    0x00308408 => {
                                                                        break 'b_308408;
                                                                    }
                                                                    0x00308418 => {
                                                                        break 'b_308418;
                                                                    }
                                                                    0x0030844c => {
                                                                        break 'b_30844c;
                                                                    }
                                                                    0x0030845c => {
                                                                        break 'b_30845c;
                                                                    }
                                                                    0x0030846c => {
                                                                        break 'b_30846c;
                                                                    }
                                                                    0x0030847c => {
                                                                        break 'b_30847c;
                                                                    }
                                                                    0x0030848c => {
                                                                        break 'b_30848c;
                                                                    }
                                                                    0x003084a8 => {
                                                                        break 'b_3084a8;
                                                                    }
                                                                    _ => {
                                                                        c.jump_out(
                                                                            t, 0x003083a0,
                                                                            0x003084cc,
                                                                        );
                                                                        return Ok(());
                                                                    }
                                                                }
                                                            }
                                                            c.cycles += 4;
                                                            c.g[V0][0] = c.lw((c.g[S0][0] as u32)
                                                                .wrapping_add(0x40));
                                                            c.g[A0][0] = c.lh((c.g[V0][0] as u32)
                                                                .wrapping_add(0x40));
                                                            let t = true;
                                                            c.g[V1][0] = c.lw((c.g[V0][0] as u32)
                                                                .wrapping_add(0x44));
                                                            if t {
                                                                break 'b_308498;
                                                            } else {
                                                                break 'b_308408;
                                                            }
                                                        }
                                                        c.cycles += 4;
                                                        c.g[V0][0] = c
                                                            .lw((c.g[S0][0] as u32)
                                                                .wrapping_add(0x40));
                                                        c.g[A0][0] = c
                                                            .lh((c.g[V0][0] as u32)
                                                                .wrapping_add(0x48));
                                                        let t = true;
                                                        c.g[V1][0] = c
                                                            .lw((c.g[V0][0] as u32)
                                                                .wrapping_add(0x4c));
                                                        if t {
                                                            break 'b_308498;
                                                        } else {
                                                            break 'b_308418;
                                                        }
                                                    }
                                                    c.cycles += 13;
                                                    c.g[V1][0] = c
                                                        .lw((c.g[S0][0] as u32).wrapping_add(0x3c));
                                                    c.g[A0][0] =
                                                        sx((c.g[A1][0] as u32).wrapping_add(0x4));
                                                    c.g[V0][0] = c
                                                        .lw((c.g[V1][0] as u32).wrapping_add(0x10));
                                                    c.sw(
                                                        (c.g[V0][0] as u32).wrapping_add(0x29c),
                                                        c.g[A0][0],
                                                    );
                                                    c.g[V1][0] = c
                                                        .lw((c.g[S0][0] as u32).wrapping_add(0x40));
                                                    c.g[A0][0] = c
                                                        .lh((c.g[V1][0] as u32).wrapping_add(0x50));
                                                    c.g[A1][0] = c
                                                        .lw((c.g[V1][0] as u32).wrapping_add(0x54));
                                                    let t = c.g[A1][0] as u32;
                                                    c.g[RA][0] = sx(0x0030843c);
                                                    c.g[A0][0] = sx((c.g[S0][0] as u32)
                                                        .wrapping_add(c.g[A0][0] as u32));
                                                    call_ptr(c, t, 0x0030843c)?;
                                                    c.g[V0][0] = c
                                                        .lw((c.g[S0][0] as u32).wrapping_add(0x3c));
                                                    c.g[V1][0] = c
                                                        .lw((c.g[V0][0] as u32).wrapping_add(0x10));
                                                    let t = true;
                                                    c.sw(
                                                        (c.g[V1][0] as u32).wrapping_add(0x29c),
                                                        0u64,
                                                    );
                                                    if t {
                                                        break 'b_3084bc;
                                                    } else {
                                                        break 'b_30844c;
                                                    }
                                                }
                                                c.cycles += 4;
                                                c.g[V0][0] =
                                                    c.lw((c.g[S0][0] as u32).wrapping_add(0x40));
                                                c.g[A0][0] =
                                                    c.lh((c.g[V0][0] as u32).wrapping_add(0x58));
                                                let t = true;
                                                c.g[V1][0] =
                                                    c.lw((c.g[V0][0] as u32).wrapping_add(0x5c));
                                                if t {
                                                    break 'b_308498;
                                                } else {
                                                    break 'b_30845c;
                                                }
                                            }
                                            c.cycles += 4;
                                            c.g[V0][0] =
                                                c.lw((c.g[S0][0] as u32).wrapping_add(0x40));
                                            c.g[A0][0] =
                                                c.lh((c.g[V0][0] as u32).wrapping_add(0x60));
                                            let t = true;
                                            c.g[V1][0] =
                                                c.lw((c.g[V0][0] as u32).wrapping_add(0x64));
                                            if t {
                                                break 'b_308498;
                                            } else {
                                                break 'b_30846c;
                                            }
                                        }
                                        c.cycles += 4;
                                        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x40));
                                        c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x68));
                                        let t = true;
                                        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x6c));
                                        if t {
                                            break 'b_308498;
                                        } else {
                                            break 'b_30847c;
                                        }
                                    }
                                    c.cycles += 4;
                                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x40));
                                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x70));
                                    let t = true;
                                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x74));
                                    if t {
                                        break 'b_308498;
                                    } else {
                                        break 'b_30848c;
                                    }
                                }
                                c.cycles += 3;
                                c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x40));
                                c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x78));
                                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x7c));
                                break 'b_308498;
                            }
                            c.cycles += 4;
                            let t = c.g[V1][0] as u32;
                            c.g[RA][0] = sx(0x003084a0);
                            c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                            call_ptr(c, t, 0x003084a0)?;
                            let t = true;
                            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x10));
                            if t {
                                break 'b_3084c0;
                            } else {
                                break 'b_3084a8;
                            }
                        }
                        c.cycles += 5;
                        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x40));
                        c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x80));
                        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x84));
                        let t = c.g[V1][0] as u32;
                        c.g[RA][0] = sx(0x003084bc);
                        c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                        call_ptr(c, t, 0x003084bc)?;
                        break 'b_3084bc;
                    }
                }
                c.cycles += 1;
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x10));
                break 'b_3084c0;
            }
        }
        c.cycles += 3;
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
        c.pc = t;
        return Ok(());
    });
}

/// Native resume of `wscript_task_handle_event` (converted from the `entries` body): any entry
/// other than 0x003083a0, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn wscript_task_handle_event_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x003083a0 => {
                    c.cycles += 8;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x20));
                    c.g[V0][0] = 0x2;
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.sd(c.g[SP][0] as u32, c.g[RA][0]);
                    c.g[S0][0] = c.g[A0][0];
                    c.g[V1][0] = c.lw(c.g[S0][0] as u32);

                    if c.g[V1][0] != c.g[V0][0] {
                        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x10));
                        pc = 0x003084c0;
                        continue;
                    }
                    pc = 0x003083c0;
                    continue;
                }
                0x003083c0 => {
                    c.cycles += 4;
                    c.g[V1][0] = c.lhu(c.g[A1][0] as u32);
                    c.g[V0][0] = (c.g[V1][0] < 0xau64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x490000;
                    if t {
                        pc = 0x003084bc;
                        continue;
                    }
                    pc = 0x003083d0;
                    continue;
                }
                0x003083d0 => {
                    c.cycles += 6;
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x6760));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[A0][0] as u32;

                    pc = t;
                    continue;
                }
                0x003083e8 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x40));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x38));
                    let t = true;
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x3c));
                    if t {
                        pc = 0x00308498;
                        continue;
                    }
                    pc = 0x003083f8;
                    continue;
                }
                0x003083f8 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x40));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x40));
                    let t = true;
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x44));
                    if t {
                        pc = 0x00308498;
                        continue;
                    }
                    pc = 0x00308408;
                    continue;
                }
                0x00308408 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x40));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                    let t = true;
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                    if t {
                        pc = 0x00308498;
                        continue;
                    }
                    pc = 0x00308418;
                    continue;
                }
                0x00308418 => {
                    c.cycles += 13;
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x3c));
                    c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x10));
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x29c), c.g[A0][0]);
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x40));
                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x50));
                    c.g[A1][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x54));
                    let t = c.g[A1][0] as u32;
                    c.g[RA][0] = sx(0x0030843c);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x0030843c)?;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x3c));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x10));
                    let t = true;
                    c.sw((c.g[V1][0] as u32).wrapping_add(0x29c), 0u64);
                    if t {
                        pc = 0x003084bc;
                        continue;
                    }
                    pc = 0x0030844c;
                    continue;
                }
                0x0030844c => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x40));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x58));
                    let t = true;
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x5c));
                    if t {
                        pc = 0x00308498;
                        continue;
                    }
                    pc = 0x0030845c;
                    continue;
                }
                0x0030845c => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x40));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x60));
                    let t = true;
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x64));
                    if t {
                        pc = 0x00308498;
                        continue;
                    }
                    pc = 0x0030846c;
                    continue;
                }
                0x0030846c => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x40));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x68));
                    let t = true;
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x6c));
                    if t {
                        pc = 0x00308498;
                        continue;
                    }
                    pc = 0x0030847c;
                    continue;
                }
                0x0030847c => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x40));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x70));
                    let t = true;
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x74));
                    if t {
                        pc = 0x00308498;
                        continue;
                    }
                    pc = 0x0030848c;
                    continue;
                }
                0x0030848c => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x40));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x78));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x7c));
                    pc = 0x00308498;
                    continue;
                }
                0x00308498 => {
                    c.cycles += 4;
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x003084a0);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x003084a0)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x10));
                    if t {
                        pc = 0x003084c0;
                        continue;
                    }
                    pc = 0x003084a8;
                    continue;
                }
                0x003084a8 => {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x40));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x80));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x84));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x003084bc);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x003084bc)?;
                    pc = 0x003084bc;
                    continue;
                }
                0x003084bc => {
                    c.cycles += 1;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x10));
                    pc = 0x003084c0;
                    continue;
                }
                0x003084c0 => {
                    c.cycles += 3;
                    c.g[RA][0] = c.ld(c.g[SP][0] as u32);
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x003083a0, 0x003084cc);
                    return Ok(());
                }
            }
        }
    });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use ssx3_ee as ee;

    // ----- s10 ------------------------------------------------------------

    // ------------------------------------------------- script and rider

    // -----------------------------------------------------------------------
    // WScriptMan_DeleteAllProcesses.

    // ------------------------------------------------------------------
    // WScript tasks.

    // -----------------------------------------------------------------------
    // 0x307d30 WScriptProcess_v06.

    // -----------------------------------------------------------------------
    // 0x307dc8 WScriptProcess_v02.

    // ------------------------------------------------------------------
    // Script engine.

    // ------------------------------------------------------------- scripting

    // --------------------------------------------------------------- Script.

    // ------------------------------------------- WScriptMan_ProcessPendingRequest

    use crate::difftest::fakes;

    // ------------------------------------------- WScriptMan_Update

    pub(crate) use crate::game::worldpainter::quadtree::tests::OC555_CTRL;
    pub(crate) use crate::game::worldpainter::quadtree::tests::OC555_MAGIC;

    pub(crate) use crate::game::worldpainter::quadtree::tests::OC555_ZERO_AT;

    /// A fake callee: the call is logged, its result is forced to 0 at the
    /// chosen index, and it returns to `ra` (or unwinds at the chosen index).
    pub(crate) fn oc555_call_fake(c: &mut Cpu, addr: u32) {
        let ra = c.g[RA][0] as u32;
        let n = c.bus.read32(fakes::LOG_COUNT);
        fakes::fake(c, addr, ra);
        if c.pc == ra && c.bus.read32(OC555_ZERO_AT) == n {
            c.g[V0][0] = 0;
        }
    }

    /// One gated fake per callee slot: `name shard slot generated address`.
    macro_rules! oc555_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $addr:literal;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(OC555_CTRL) != OC555_MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($name), ee::$shard::$gen);
                    }
                    oc555_call_fake(c, $addr)
                }
            )*
            pub(crate) fn oc555_install_fakes() {
                $(
                    fakes::hook(
                        std::ptr::addr_of_mut!(ee::$shard::$slot),
                        $name,
                        fakes::prev_cell($name),
                    );
                )*
            }
        };
    }

    oc555_fakes! {
        oc555_f_mem_free s06 OVERRIDE_002523A8 f_002523a8__generated 0x0025_23a8;
        oc555_f_mem_copy s14 OVERRIDE_003E6574 f_003e6574__generated 0x003e_6574;
        oc555_f_mem_set s14 OVERRIDE_003E6448 f_003e6448__generated 0x003e_6448;
        oc555_f_thread_create s14 OVERRIDE_003E50C8 f_003e50c8__generated 0x003e_50c8;
        oc555_f_thread_yield s14 OVERRIDE_003E5398 f_003e5398__generated 0x003e_5398;
        oc555_f_mutex_lock s14 OVERRIDE_003E5700 f_003e5700__generated 0x003e_5700;
        oc555_f_mutex_unlock s14 OVERRIDE_003E5760 f_003e5760__generated 0x003e_5760;
        oc555_f_resize s10 OVERRIDE_00319BD8 f_00319bd8__generated 0x0031_9bd8;
        oc555_f_new_named s10 OVERRIDE_00317E30 f_00317e30__generated 0x0031_7e30;
        oc555_f_ea_alloc s10 OVERRIDE_00317D70 f_00317d70__generated 0x0031_7d70;
        oc555_f_task_ctor s10 OVERRIDE_00308228 f_00308228__generated 0x0030_8228;
        oc555_f_task_init s10 OVERRIDE_00308278 f_00308278__generated 0x0030_8278;
        oc555_f_lookup_func s10 OVERRIDE_00309B70 f_00309b70__generated 0x0030_9b70;
        oc555_f_call_226600 s05 OVERRIDE_00226600 f_00226600__generated 0x0022_6600;
        oc555_f_call_2224a8 s05 OVERRIDE_002224A8 f_002224a8__generated 0x0022_24a8;
        oc555_f_call_2224b8 s05 OVERRIDE_002224B8 f_002224b8__generated 0x0022_24b8;
        oc555_f_call_224da0 s05 OVERRIDE_00224DA0 f_00224da0__generated 0x0022_4da0;
        oc555_f_call_224df0 s05 OVERRIDE_00224DF0 f_00224df0__generated 0x0022_4df0;
        oc555_f_call_225b90 s05 OVERRIDE_00225B90 f_00225b90__generated 0x0022_5b90;
    }
}
