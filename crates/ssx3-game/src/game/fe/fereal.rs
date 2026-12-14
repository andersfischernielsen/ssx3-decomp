//! `src/fe/fereal.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;
use crate::abi::r32;

use crate::call::call_ptr;
use crate::call::guest;

use crate::call::Callee;

use crate::events::deliver_event_here;
use crate::events::event_due;

use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] =
    &[(0x001a_27a0, boot_movies_update, "ssx_BootMoviesUpdate")];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {}

/// A `gp`-relative global address.
#[inline(always)]
pub(crate) fn gp(c: &Cpu, off: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off as u32)
}

/// `addiu sp, sp, -n`.
#[inline(always)]
pub(crate) fn open(c: &mut Cpu, n: u32) {
    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(n));
}

/// `addiu sp, sp, n; jr ra` (with `ra` already reloaded by the caller).
#[inline(always)]
pub(crate) fn close(c: &mut Cpu, n: u32) {
    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(n));
    abi::ret(c);
}

// ---------------------------------------------------------------------------
// `FEModule_LoadAnimData` (0x001a2b00).
//
// `void cRealFE::loadCharAnimations()`: load the character-animation table
// file and install its (single) entry.

/// `ssx_BootMoviesUpdate` (0x1a27a0): the boot movies (EA logo, THX, the
/// intro), one at a time. The original lets X or Start skip only the intro:
/// it sets the "skippable" flag (`+0xb5ad8`) for the intro and clears it for
/// the logos when each starts. Here the flag is set while any of them plays
/// (`+0xb5ad4`, the player), so the game's own skip check (bindings 0x70 and
/// 0x7a) ends the logos too. Runs without movies (headless, the replays)
/// never see a player and are unchanged.
pub fn boot_movies_update(c: &mut Cpu) {
    let fe = r32(c, A0);
    if c.bus.read32(fe.wrapping_add(BOOT_PLAYER)) != 0 {
        c.bus.write32(fe.wrapping_add(BOOT_SKIPPABLE), 1);
    }
    boot_movies_update_orig(c);
}

/// Native body of `ssx_BootMoviesUpdate` (0x1a27a0) as the original runs it, converted from the generated code (registers,
/// cycles and calls as the original).
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn boot_movies_update_orig(c: &mut Cpu) {
    guest(c, |c| {
        'b_1a2ae4: {
            c.cycles += 13;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x90));
            c.g[V0][0] = 0xb0000;
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x60));
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x80));
            c.g[S2][0] = c.g[A0][0];
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x70));
            c.g[S0][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[V0][0] as u32));
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x50));
            c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x40));
            c.sd((c.g[SP][0] as u32).wrapping_add(0x30), c.g[RA][0]);
            c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x5adc));
            if c.g[V1][0] != 0u64 {
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x80));
                break 'b_1a2ae4;
            } else {
                'b_1a2ae0: {
                    'b_1a2a40: {
                        'b_1a2958: {
                            c.cycles += 5;
                            c.g[RA][0] = sx(0x001a27dc);
                            call_ptr(c, 0x00231d18, 0x001a27dc)?;
                            c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x5ad4));
                            let t = c.g[V0][0] != 0u64;
                            c.g[V0][0] = 0xb0000;
                            if t {
                                break 'b_1a2958;
                            } else {
                                'b_1a2944: {
                                    c.cycles += 3;
                                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x1724));
                                    let t = c.g[V0][0] == 0u64;
                                    c.g[A1][0] = 0x460000;
                                    if t {
                                        break 'b_1a2944;
                                    } else {
                                        'b_1a2924: {
                                            'b_1a2920: {
                                                'b_1a2884: {
                                                    'b_1a2874: {
                                                        'b_1a2854: {
                                                            c.cycles += 17;
                                                            c.g[A2][0] = 0x100;
                                                            c.g[A1][0] = sx((c.g[A1][0] as u32)
                                                                .wrapping_add(0x1320));
                                                            c.g[A3][0] = 0u64;
                                                            c.g[RA][0] = sx(0x001a2808);
                                                            c.g[A0][0] = 0x44;
                                                            call_ptr(c, 0x00317d70, 0x001a2808)?;
                                                            c.g[RA][0] = sx(0x001a2810);
                                                            c.g[A0][0] = c.g[V0][0];
                                                            call_ptr(c, 0x002533c8, 0x001a2810)?;
                                                            c.g[RA][0] = sx(0x001a2818);
                                                            c.sw(
                                                                (c.g[S0][0] as u32)
                                                                    .wrapping_add(0x5ad4),
                                                                c.g[V0][0],
                                                            );
                                                            call_ptr(c, 0x0028b180, 0x001a2818)?;
                                                            c.g[RA][0] = sx(0x001a2820);
                                                            c.g[A0][0] = sx((c.g[V0][0] as u32)
                                                                .wrapping_add(0x118));
                                                            call_ptr(c, 0x002b3a70, 0x001a2820)?;
                                                            c.g[RA][0] = sx(0x001a2828);
                                                            c.g[A0][0] = c.g[SP][0];
                                                            call_ptr(c, 0x00253390, 0x001a2828)?;
                                                            c.g[A1][0] = c.lw((c.g[GP][0] as u32)
                                                                .wrapping_sub(0x1724));
                                                            c.g[V0][0] = c.g[A1][0] & 0x1;
                                                            let t = c.g[V0][0] == 0u64;
                                                            c.sw(
                                                                (c.g[S0][0] as u32)
                                                                    .wrapping_add(0x5ad8),
                                                                0u64,
                                                            );
                                                            if t {
                                                                break 'b_1a2854;
                                                            } else {
                                                                c.cycles += 7;
                                                                c.g[V1][0] = 0x440000;
                                                                c.g[V0][0] = 0xffffffffffff0000;
                                                                c.g[A0][0] = c
                                                                    .lw((c.g[V1][0] as u32)
                                                                        .wrapping_add(0x1248));
                                                                c.g[V0][0] = c.g[V0][0] | 0xfffe;
                                                                c.g[V0][0] =
                                                                    c.g[A1][0] & c.g[V0][0];
                                                                let t = true;
                                                                c.g[V1][0] = 0x1;
                                                                if t {
                                                                    break 'b_1a2874;
                                                                } else {
                                                                    break 'b_1a2854;
                                                                }
                                                            }
                                                        }
                                                        c.cycles += 3;
                                                        c.g[V0][0] = c.g[A1][0] & 0x2;
                                                        let t = c.g[V0][0] == 0u64;
                                                        c.g[V1][0] = 0x440000;
                                                        if t {
                                                            break 'b_1a2884;
                                                        } else {
                                                            c.cycles += 5;
                                                            c.g[V0][0] = 0xffffffffffff0000;
                                                            c.g[A0][0] = c.lw((c.g[V1][0] as u32)
                                                                .wrapping_add(0x124c));
                                                            c.g[V0][0] = c.g[V0][0] | 0xfffd;
                                                            c.g[V0][0] = c.g[A1][0] & c.g[V0][0];
                                                            c.g[V1][0] = 0x2;
                                                            break 'b_1a2874;
                                                        }
                                                    }
                                                    c.cycles += 4;
                                                    c.sw(c.g[SP][0] as u32, c.g[A0][0]);
                                                    c.sw(
                                                        (c.g[GP][0] as u32).wrapping_sub(0x1724),
                                                        c.g[V0][0],
                                                    );
                                                    let t = true;
                                                    c.sw(
                                                        (c.g[GP][0] as u32).wrapping_sub(0x1720),
                                                        c.g[V1][0],
                                                    );
                                                    if t {
                                                        break 'b_1a2920;
                                                    } else {
                                                        break 'b_1a2884;
                                                    }
                                                }
                                                c.cycles += 3;
                                                c.g[V0][0] = c.g[A1][0] & 0x4;
                                                let t = c.g[V0][0] == 0u64;
                                                c.g[V0][0] = 0x1;
                                                if t {
                                                    break 'b_1a2924;
                                                } else {
                                                    'b_1a28ec: {
                                                        'b_1a28e4: {
                                                            c.cycles += 11;
                                                            c.g[RA][0] = sx(0x001a2898);
                                                            call_ptr(c, 0x0014dc80, 0x001a2898)?;
                                                            c.g[A0][0] = c.g[V0][0];
                                                            c.g[RA][0] = sx(0x001a28a4);
                                                            c.g[A1][0] = 0x4;
                                                            call_ptr(c, 0x0014dd58, 0x001a28a4)?;
                                                            c.g[V1][0] = 0x530000;
                                                            c.g[V0][0] = c.lw((c.g[V1][0] as u32)
                                                                .wrapping_add(0x5610));
                                                            c.g[V0][0] =
                                                                sx((c.g[V0][0] as u32) >> 22);
                                                            c.g[V0][0] = c.g[V0][0] & 0x7;
                                                            let t = c.g[V0][0] != 0u64;
                                                            c.g[V0][0] = 0x440000;
                                                            if t {
                                                                break 'b_1a28e4;
                                                            } else {
                                                                'b_1a28e0: {
                                                                    c.cycles += 6;
                                                                    c.g[RA][0] = sx(0x001a28c4);
                                                                    call_ptr(
                                                                        c, 0x0028b180, 0x001a28c4,
                                                                    )?;
                                                                    c.g[RA][0] = sx(0x001a28cc);
                                                                    c.g[A0][0] = c.g[V0][0];
                                                                    call_ptr(
                                                                        c, 0x00289de0, 0x001a28cc,
                                                                    )?;
                                                                    let t = c.g[V0][0] == 0u64;
                                                                    c.g[V0][0] = 0x440000;
                                                                    if t {
                                                                        break 'b_1a28e0;
                                                                    } else {
                                                                        c.cycles += 3;
                                                                        c.g[V1][0] = c.lw((c.g[GP]
                                                                            [0]
                                                                            as u32)
                                                                            .wrapping_sub(0x1710));
                                                                        let t = true;
                                                                        c.g[A0][0] = c.lw((c.g[V0]
                                                                            [0]
                                                                            as u32)
                                                                            .wrapping_add(0x1250));
                                                                        if t {
                                                                            break 'b_1a28ec;
                                                                        } else {
                                                                            break 'b_1a28e0;
                                                                        }
                                                                    }
                                                                }
                                                                c.cycles += 1;
                                                                c.g[V0][0] = 0x440000;
                                                                break 'b_1a28e4;
                                                            }
                                                        }
                                                        c.cycles += 2;
                                                        c.g[V1][0] = c.lw((c.g[GP][0] as u32)
                                                            .wrapping_sub(0x170c));
                                                        c.g[A0][0] = c.lw((c.g[V0][0] as u32)
                                                            .wrapping_add(0x1254));
                                                        break 'b_1a28ec;
                                                    }
                                                    c.cycles += 13;
                                                    c.sw(
                                                        (c.g[SP][0] as u32).wrapping_add(0x4),
                                                        c.g[V1][0],
                                                    );
                                                    c.sw(c.g[SP][0] as u32, c.g[A0][0]);
                                                    c.g[A0][0] = c
                                                        .lw((c.g[GP][0] as u32)
                                                            .wrapping_sub(0x1724));
                                                    c.g[V0][0] = 0xffffffffffff0000;
                                                    c.g[V0][0] = c.g[V0][0] | 0xfffb;
                                                    c.g[A1][0] = 0x4;
                                                    c.g[A0][0] = c.g[A0][0] & c.g[V0][0];
                                                    c.g[V1][0] = 0xb0000;
                                                    c.sw(
                                                        (c.g[GP][0] as u32).wrapping_sub(0x1724),
                                                        c.g[A0][0],
                                                    );
                                                    c.g[V1][0] = sx((c.g[S2][0] as u32)
                                                        .wrapping_add(c.g[V1][0] as u32));
                                                    c.sw(
                                                        (c.g[GP][0] as u32).wrapping_sub(0x1720),
                                                        c.g[A1][0],
                                                    );
                                                    c.g[V0][0] = 0x1;
                                                    c.sw(
                                                        (c.g[V1][0] as u32).wrapping_add(0x5ad8),
                                                        c.g[V0][0],
                                                    );
                                                    break 'b_1a2920;
                                                }
                                            }
                                            c.cycles += 1;
                                            c.g[V0][0] = 0x1;
                                            break 'b_1a2924;
                                        }
                                        c.cycles += 8;
                                        c.g[S0][0] = 0xb0000;
                                        c.sw((c.g[SP][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                                        c.g[S0][0] =
                                            sx((c.g[S2][0] as u32).wrapping_add(c.g[S0][0] as u32));
                                        c.g[A1][0] = c.g[SP][0];
                                        c.g[RA][0] = sx(0x001a293c);
                                        c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x5ad4));
                                        call_ptr(c, 0x002534a8, 0x001a293c)?;
                                        c.g[RA][0] = sx(0x001a2944);
                                        c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x5ad4));
                                        call_ptr(c, 0x00253860, 0x001a2944)?;
                                        break 'b_1a2944;
                                    }
                                }
                                c.cycles += 5;
                                c.g[V0][0] = 0xb0000;
                                c.g[V0][0] =
                                    sx((c.g[S2][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x5ad4));
                                let t = c.g[V1][0] == 0u64;
                                c.g[V0][0] = 0xb0000;
                                if t {
                                    break 'b_1a2a40;
                                } else {
                                    break 'b_1a2958;
                                }
                            }
                        }
                        'b_1a29f8: {
                            c.cycles += 5;
                            c.g[S0][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[V0][0] as u32));
                            c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x5ad4));
                            c.g[S3][0] = c.lw(c.g[A0][0] as u32);
                            let t = c.g[S3][0] != 0u64;
                            c.g[V0][0] = 0xb0000;
                            if t {
                                break 'b_1a29f8;
                            } else {
                                'b_1a29f0: {
                                    c.cycles += 5;
                                    c.g[RA][0] = sx(0x001a2974);
                                    call_ptr(c, 0x00253938, 0x001a2974)?;
                                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x5ad8));
                                    let t = c.g[V0][0] == 0u64;
                                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                                    if t {
                                        break 'b_1a29f0;
                                    } else {
                                        c.cycles += 2;
                                        c.g[S1][0] = 0u64;
                                        c.g[S4][0] = 0x1;
                                        'l_1a2988: loop {
                                            'b_1a29ac: {
                                                c.cycles += 6;
                                                c.g[V1][0] = sx((c.g[S1][0] as u32) << 2);
                                                c.g[V0][0] = sx((c.g[V0][0] as u32)
                                                    .wrapping_add(c.g[V1][0] as u32));
                                                c.g[S0][0] =
                                                    c.lw((c.g[V0][0] as u32).wrapping_add(0xb0));
                                                c.g[V0][0] = c.lw(c.g[S0][0] as u32);
                                                let t = c.g[V0][0] == 0u64;
                                                c.g[A0][0] = 0u64;
                                                if t {
                                                    break 'b_1a29ac;
                                                } else {
                                                    c.cycles += 3;
                                                    c.g[V0][0] = c.lw(c.g[V0][0] as u32);
                                                    c.g[A0][0] = c.g[S4][0];
                                                    if c.g[V0][0] == 0 {
                                                        c.g[A0][0] = 0u64;
                                                    }
                                                    break 'b_1a29ac;
                                                }
                                            }
                                            'b_1a29e4: {
                                                'b_1a29e0: {
                                                    c.cycles += 2;
                                                    let t = c.g[A0][0] == 0u64;
                                                    c.g[A0][0] = c.g[S0][0];
                                                    if t {
                                                        break 'b_1a29e0;
                                                    } else {
                                                        c.cycles += 4;
                                                        c.g[RA][0] = sx(0x001a29bc);
                                                        c.g[A1][0] = 0x70;
                                                        call_ptr(c, 0x00320c48, 0x001a29bc)?;
                                                        if c.g[V0][0] != 0u64 {
                                                            c.g[S3][0] = 0x1;
                                                            break 'b_1a29f0;
                                                        } else {
                                                            c.cycles += 5;
                                                            c.g[A0][0] = c.g[S0][0];
                                                            c.g[RA][0] = sx(0x001a29d0);
                                                            c.g[A1][0] = 0x7a;
                                                            call_ptr(c, 0x00320c48, 0x001a29d0)?;
                                                            if c.g[V0][0] == 0u64 {
                                                                c.g[S1][0] = sx((c.g[S1][0]
                                                                    as u32)
                                                                    .wrapping_add(0x1));
                                                                break 'b_1a29e4;
                                                            } else {
                                                                c.cycles += 2;
                                                                let t = true;
                                                                c.g[S3][0] = 0x1;
                                                                if t {
                                                                    break 'b_1a29f0;
                                                                } else {
                                                                    break 'b_1a29e0;
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                                c.cycles += 1;
                                                c.g[S1][0] =
                                                    sx((c.g[S1][0] as u32).wrapping_add(0x1));
                                                break 'b_1a29e4;
                                            }
                                            c.cycles += 3;
                                            c.g[V0][0] = ((c.g[S1][0] as i64) < 2i64) as u64;
                                            let t = c.g[V0][0] != 0u64;
                                            c.g[V0][0] =
                                                c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                                            if t {
                                                if event_due(c) {
                                                    deliver_event_here(c, 0x001a2988);
                                                }
                                                continue 'l_1a2988;
                                            } else {
                                                break 'b_1a29f0;
                                            }
                                        }
                                    }
                                }
                                c.cycles += 2;
                                let t = c.g[S3][0] == 0u64;
                                c.g[V0][0] = 0xb0000;
                                if t {
                                    break 'b_1a2ae0;
                                } else {
                                    break 'b_1a29f8;
                                }
                            }
                        }
                        'b_1a2a14: {
                            c.cycles += 4;
                            c.g[S0][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[V0][0] as u32));
                            c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x5ad4));
                            let t = c.g[A0][0] == 0u64;
                            c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x1724));
                            if t {
                                break 'b_1a2a14;
                            } else {
                                c.cycles += 3;
                                c.g[RA][0] = sx(0x001a2a10);
                                c.g[A1][0] = 0x3;
                                call_ptr(c, 0x00253418, 0x001a2a10)?;
                                c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x1724));
                                break 'b_1a2a14;
                            }
                        }
                        c.cycles += 5;
                        c.g[V0][0] = 0x1;
                        c.sw((c.g[S0][0] as u32).wrapping_add(0x5adc), c.g[V0][0]);
                        c.sw((c.g[S0][0] as u32).wrapping_add(0x5ad8), 0u64);
                        let t = c.g[V1][0] != 0u64;
                        c.sw((c.g[S0][0] as u32).wrapping_add(0x5ad4), 0u64);
                        if t {
                            break 'b_1a2ae0;
                        } else {
                            c.cycles += 6;
                            c.g[RA][0] = sx(0x001a2a30);
                            call_ptr(c, 0x0028b180, 0x001a2a30)?;
                            c.g[RA][0] = sx(0x001a2a38);
                            c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x118));
                            call_ptr(c, 0x002b3a98, 0x001a2a38)?;
                            let t = true;
                            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x80));
                            if t {
                                break 'b_1a2ae4;
                            } else {
                                break 'b_1a2a40;
                            }
                        }
                    }
                    'b_1a2a68: {
                        'b_1a2a60: {
                            c.cycles += 4;
                            c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                            c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4));
                            let t = c.g[V1][0] != 0u64;
                            c.g[V0][0] = 0x1;
                            if t {
                                break 'b_1a2a60;
                            } else {
                                c.cycles += 4;
                                c.g[RA][0] = sx(0x001a2a58);
                                c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0xc));
                                call_ptr(c, 0x00398038, 0x001a2a58)?;
                                let t = true;
                                c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0xa0));
                                if t {
                                    break 'b_1a2a68;
                                } else {
                                    break 'b_1a2a60;
                                }
                            }
                        }
                        c.cycles += 2;
                        c.sw((c.g[S2][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                        c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0xa0));
                        break 'b_1a2a68;
                    }
                    'b_1a2aa8: {
                        c.cycles += 13;
                        c.g[A1][0] = sx((c.g[S2][0] as u32).wrapping_add(0x10));
                        c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x18));
                        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x1c));
                        let t = c.g[V1][0] as u32;
                        c.g[RA][0] = sx(0x001a2a7c);
                        c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                        call_ptr(c, t, 0x001a2a7c)?;
                        c.g[RA][0] = sx(0x001a2a84);
                        c.g[A0][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1a70));
                        Callee {
                            addr: 0x0019d250,
                            f: ee::s03::BoltFile_CacheUpdate,
                        }
                        .call(c, 0x001a2a84)?;
                        c.g[RA][0] = sx(0x001a2a8c);
                        c.g[A0][0] = sx((c.g[S2][0] as u32).wrapping_add(0xb0));
                        Callee {
                            addr: 0x001a0608,
                            f: ee::s03::FEModule_UpdateRiderPreviews,
                        }
                        .call(c, 0x001a2a8c)?;
                        c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                        c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x11c));
                        let t = c.g[A0][0] == 0u64;
                        c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x704));
                        if t {
                            break 'b_1a2aa8;
                        } else {
                            c.cycles += 3;
                            c.g[RA][0] = sx(0x001a2aa4);
                            Callee {
                                addr: 0x001a39f0,
                                f: ee::s03::FEAsyncManager_Update,
                            }
                            .call(c, 0x001a2aa4)?;
                            c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x704));
                            break 'b_1a2aa8;
                        }
                    }
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A0][0] = 0xb0000;
                    if t {
                        break 'b_1a2ae0;
                    } else {
                        c.cycles += 10;
                        c.g[A0][0] = c.g[A0][0] | 0x5ab0;
                        c.g[RA][0] = sx(0x001a2abc);
                        c.g[A0][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                        call_ptr(c, 0x00263828, 0x001a2abc)?;
                        c.g[A0][0] = 0xb0000;
                        c.g[A0][0] = c.g[A0][0] | 0x5abc;
                        c.g[RA][0] = sx(0x001a2acc);
                        c.g[A0][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                        call_ptr(c, 0x00263cf0, 0x001a2acc)?;
                        c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0xc8));
                        let t = c.g[A0][0] == 0u64;
                        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x80));
                        if t {
                            break 'b_1a2ae4;
                        } else {
                            c.cycles += 2;
                            c.g[RA][0] = sx(0x001a2ae0);
                            call_ptr(c, 0x0025ac50, 0x001a2ae0)?;
                            break 'b_1a2ae0;
                        }
                    }
                }
                c.cycles += 1;
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x80));
                break 'b_1a2ae4;
            }
        }
        c.cycles += 7;
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x30));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
        c.pc = t;
        return Ok(());
        Ok(())
    });
}

/// The front-end module's boot movie player and its "skippable" flag.
const BOOT_PLAYER: u32 = 0xb5ad4;
const BOOT_SKIPPABLE: u32 = 0xb5ad8;

// ------------------------------------------------------------ FEModule_Render

// `FEModule_Load` (0x001a1ec0) is ported and installed from game/sound/streamsys.rs.

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::fakes::machine;
    use crate::difftest::fakes::vtable;

    use crate::difftest::fill;

    use crate::difftest::scramble;
    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    use ssx3_ee as ee;
    use ssx3_ee_rt::funcs::GuestFn;

    /// Scrambled registers with a game-like `gp` (no fake call hooks: these
    /// tests only use callees that are already ported or reach no unknown
    /// code).
    pub(crate) fn base(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let mut r = Rng(0x31_0102 ^ ((seed as u64) << 9) ^ salt);
        scramble(c, &mut r);
        c.g[GP][0] = GAME_GP as u64;
        r
    }

    /// A two-word object at `obj` whose `+off` vtable slot calls the fake.
    pub(crate) fn fake_slot(c: &mut Cpu, r: &mut Rng, obj: u32, off: u32, slot: u32) {
        let vt = vtable(c, r, &[slot]);
        c.bus.write32(obj + off, vt);
    }

    pub(crate) const SELF2: u32 = DATA + 0x19000;

    /// With no movie playing the wrapper is the original; while a logo plays
    /// it is marked skippable. (`+0xb5adc` set: the update returns at once,
    /// so only the flag differs.)
    #[test]
    fn boot_movies_update_makes_the_logos_skippable() {
        const FE: u32 = 0x0010_0000;
        for playing in [0u32, 0x0080_0000] {
            let run = |f: GuestFn| {
                let mut c = crate::difftest::fresh();
                c.pc = 0x001a_27a0;
                c.g[A0][0] = FE as u64;
                c.bus.write32(FE + 0xb5adc, 1);
                c.bus.write32(FE + BOOT_PLAYER, playing);
                f(&mut c);
                (c.pc, c.bus.read32(FE + BOOT_SKIPPABLE))
            };
            let (pc_g, flag_g) = run(ee::s03::f_001a27a0__generated);
            let (pc_h, flag_h) = run(boot_movies_update);
            assert_eq!(pc_g, pc_h);
            assert_eq!(flag_g, 0);
            assert_eq!(flag_h, (playing != 0) as u32, "player {playing:#x}");
        }
    }

    use crate::difftest::fakes;

    use std::sync::atomic::AtomicUsize;

    pub(crate) use crate::game::fe::festatecharsetup::tests::OC787_CTRL;
    pub(crate) use crate::game::fe::festatecharsetup::tests::OC787_MAGIC;

    /// The mailbox word of the fake for `addr` (0: the fake's own pointer).
    pub(crate) fn oc787_mail(addr: u32) -> u32 {
        DATA + 0x32_1000 + (addr & 0xffc)
    }

    /// The fake callee: logs the call like `fakes::fake_call`, then returns the
    /// forced result of its mailbox unless it unwound.
    pub(crate) fn oc787_fake_call(c: &mut Cpu, addr: u32) {
        let ra = c.g[RA][0] as u32;
        let mail = c.bus.read32(oc787_mail(addr));
        fakes::fake_call(c, addr);
        if c.pc == ra && mail != 0 {
            c.g[V0][0] = (mail - 3) as u64;
        }
    }

    macro_rules! oc787_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC787_CTRL) != OC787_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc787_fake_call(c, $addr);
                }
            )*
            pub(crate) fn oc787_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc787_fakes!(
        (
            oc787_fk_14dc80,
            OC787_PREV_14DC80,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated,
            0x0014_dc80
        ),
        (
            oc787_fk_14dd58,
            OC787_PREV_14DD58,
            ee::s01::OVERRIDE_0014DD58,
            ee::s01::f_0014dd58__generated,
            0x0014_dd58
        ),
        (
            oc787_fk_14eec8,
            OC787_PREV_14EEC8,
            ee::s01::OVERRIDE_0014EEC8,
            ee::s01::f_0014eec8__generated,
            0x0014_eec8
        ),
        (
            oc787_fk_15e050,
            OC787_PREV_15E050,
            ee::s01::OVERRIDE_0015E050,
            ee::s01::f_0015e050__generated,
            0x0015_e050
        ),
        (
            oc787_fk_14de28,
            OC787_PREV_14DE28,
            ee::s01::OVERRIDE_0014DE28,
            ee::s01::f_0014de28__generated,
            0x0014_de28
        ),
        (
            oc787_fk_14de68,
            OC787_PREV_14DE68,
            ee::s01::OVERRIDE_0014DE68,
            ee::s01::f_0014de68__generated,
            0x0014_de68
        ),
        (
            oc787_fk_182ec0,
            OC787_PREV_182EC0,
            ee::s02::OVERRIDE_00182EC0,
            ee::s02::f_00182ec0__generated,
            0x0018_2ec0
        ),
        (
            oc787_fk_1831d0,
            OC787_PREV_1831D0,
            ee::s02::OVERRIDE_001831D0,
            ee::s02::f_001831d0__generated,
            0x0018_31d0
        ),
        (
            oc787_fk_195e58,
            OC787_PREV_195E58,
            ee::s02::OVERRIDE_00195E58,
            ee::s02::f_00195e58__generated,
            0x0019_5e58
        ),
        (
            oc787_fk_1a0648,
            OC787_PREV_1A0648,
            ee::s03::OVERRIDE_001A0648,
            ee::s03::f_001a0648__generated,
            0x001a_0648
        ),
        (
            oc787_fk_287f00,
            OC787_PREV_287F00,
            ee::s07::OVERRIDE_00287F00,
            ee::s07::f_00287f00__generated,
            0x0028_7f00
        ),
        (
            oc787_fk_28b1d8,
            OC787_PREV_28B1D8,
            ee::s07::OVERRIDE_0028B1D8,
            ee::s07::f_0028b1d8__generated,
            0x0028_b1d8
        ),
        (
            oc787_fk_2948a0,
            OC787_PREV_2948A0,
            ee::s07::OVERRIDE_002948A0,
            ee::s07::f_002948a0__generated,
            0x0029_48a0
        ),
        (
            oc787_fk_296e20,
            OC787_PREV_296E20,
            ee::s08::OVERRIDE_00296E20,
            ee::s08::f_00296e20__generated,
            0x0029_6e20
        ),
        (
            oc787_fk_297438,
            OC787_PREV_297438,
            ee::s08::OVERRIDE_00297438,
            ee::s08::f_00297438__generated,
            0x0029_7438
        ),
        (
            oc787_fk_29b3c0,
            OC787_PREV_29B3C0,
            ee::s08::OVERRIDE_0029B3C0,
            ee::s08::f_0029b3c0__generated,
            0x0029_b3c0
        ),
        (
            oc787_fk_2ad5f0,
            OC787_PREV_2AD5F0,
            ee::s08::OVERRIDE_002AD5F0,
            ee::s08::f_002ad5f0__generated,
            0x002a_d5f0
        ),
        (
            oc787_fk_2ad848,
            OC787_PREV_2AD848,
            ee::s08::OVERRIDE_002AD848,
            ee::s08::f_002ad848__generated,
            0x002a_d848
        ),
        (
            oc787_fk_2ade88,
            OC787_PREV_2ADE88,
            ee::s08::OVERRIDE_002ADE88,
            ee::s08::f_002ade88__generated,
            0x002a_de88
        ),
        (
            oc787_fk_2b6900,
            OC787_PREV_2B6900,
            ee::s08::OVERRIDE_002B6900,
            ee::s08::f_002b6900__generated,
            0x002b_6900
        ),
        (
            oc787_fk_317670,
            OC787_PREV_317670,
            ee::s10::OVERRIDE_00317670,
            ee::s10::f_00317670__generated,
            0x0031_7670
        ),
        (
            oc787_fk_369ff8,
            OC787_PREV_369FF8,
            ee::s12::OVERRIDE_00369FF8,
            ee::s12::f_00369ff8__generated,
            0x0036_9ff8
        ),
        (
            oc787_fk_39d860,
            OC787_PREV_39D860,
            ee::s13::OVERRIDE_0039D860,
            ee::s13::f_0039d860__generated,
            0x0039_d860
        ),
        (
            oc787_fk_397948,
            OC787_PREV_397948,
            ee::s13::OVERRIDE_00397948,
            ee::s13::f_00397948__generated,
            0x0039_7948
        ),
        (
            oc787_fk_3a0c70,
            OC787_PREV_3A0C70,
            ee::s13::OVERRIDE_003A0C70,
            ee::s13::f_003a0c70__generated,
            0x003a_0c70
        ),
        (
            oc787_fk_3d9a40,
            OC787_PREV_3D9A40,
            ee::s14::OVERRIDE_003D9A40,
            ee::s14::f_003d9a40__generated,
            0x003d_9a40
        ),
        (
            oc787_fk_3e6448,
            OC787_PREV_3E6448,
            ee::s14::OVERRIDE_003E6448,
            ee::s14::f_003e6448__generated,
            0x003e_6448
        ),
    );

    /// Gate word of this test's callee fakes (in the machine's own RAM).
    const CS_CTRL: u32 = DATA + 0x38_0000;

    const CS_MAGIC: u32 = 0x0815_c5a7;

    /// Every callee of the function under test; all are faked (the real
    /// chains reach the disc loader and the state constructors, which run
    /// away on test data).
    const CS_ADDRS: [u32; 40] = [
        0x0014_4df0,
        0x0014_51e8,
        0x0014_5c38,
        0x0014_6d98,
        0x0014_dc80,
        0x0014_dd58,
        0x0018_1090,
        0x0018_28c0,
        0x0018_3238,
        0x0018_3a98,
        0x0018_5a18,
        0x0018_6610,
        0x0018_8ee8,
        0x0018_a258,
        0x0018_c0e8,
        0x0018_c658,
        0x0018_d240,
        0x0018_d7f0,
        0x0018_eca0,
        0x0019_0858,
        0x0019_1360,
        0x0019_2d00,
        0x0019_4738,
        0x0019_4a60,
        0x0019_5498,
        0x0019_6b90,
        0x0019_8db8,
        0x001a_0708,
        0x001a_3218,
        0x001a_86e8,
        0x001b_3f78,
        0x001b_fbb8,
        0x001d_1128,
        0x001d_4bc8,
        0x001f_3ff8,
        0x001f_54b0,
        0x0023_2720,
        0x0023_2738,
        0x0031_6ef8,
        0x0031_7d70,
    ];

    fn cs_idx(addr: u32) -> u32 {
        CS_ADDRS
            .iter()
            .position(|&a| a == addr)
            .expect("fake address") as u32
    }

    /// The fake callee: logs the call like `fakes::fake_call`, then returns a
    /// small number (the allocator, constructors and library lookups keep
    /// the fake's pointer), or 0 for the calls the fixture's per-callee mask
    /// picks (bit n = nth call of that callee: a failed allocation, a
    /// missing object).
    fn cs_fake_call(c: &mut Cpu, addr: u32) {
        let i = cs_idx(addr);
        let (mask, count) = (CS_CTRL + 0x100 + 4 * i, CS_CTRL + 0x300 + 4 * i);
        let n = c.bus.read32(count);
        c.bus.write32(count, n.wrapping_add(1));
        let zm = c.bus.read32(mask);
        let ra = c.g[RA][0] as u32;
        fakes::fake_call(c, addr);
        if c.pc != ra {
            return;
        }
        let zero = n < 32 && zm >> n & 1 != 0;
        if zero {
            c.g[V0][0] = 0;
        } else if !matches!(
            addr,
            0x0014_dc80
                | 0x0014_dd58
                | 0x0018_1090
                | 0x0018_28c0
                | 0x0018_3238
                | 0x0018_3a98
                | 0x0018_5a18
                | 0x0018_6610
                | 0x0018_8ee8
                | 0x0018_a258
                | 0x0018_c0e8
                | 0x0018_c658
                | 0x0018_d240
                | 0x0018_d7f0
                | 0x0018_eca0
                | 0x0019_0858
                | 0x0019_1360
                | 0x0019_2d00
                | 0x0019_4738
                | 0x0019_4a60
                | 0x0019_5498
                | 0x0019_6b90
                | 0x0019_8db8
                | 0x001a_3218
                | 0x001b_3f78
                | 0x001b_fbb8
                | 0x001d_1128
                | 0x001d_4bc8
                | 0x001f_3ff8
                | 0x001f_54b0
                | 0x0023_2720
                | 0x0023_2738
                | 0x0031_6ef8
                | 0x0031_7d70
        ) {
            c.g[V0][0] >>= 4;
            c.g[V0][0] &= 3;
        }
    }

    macro_rules! cs_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(CS_CTRL) != CS_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    cs_fake_call(c, $addr);
                }
            )*
            fn cs_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    cs_fakes!(
        (
            cs_fk_00144df0,
            CS_PREV_00144DF0,
            ee::s01::OVERRIDE_00144DF0,
            ee::s01::f_00144df0__generated,
            0x0014_4df0
        ),
        (
            cs_fk_001451e8,
            CS_PREV_001451E8,
            ee::s01::OVERRIDE_001451E8,
            ee::s01::f_001451e8__generated,
            0x0014_51e8
        ),
        (
            cs_fk_00145c38,
            CS_PREV_00145C38,
            ee::s01::OVERRIDE_00145C38,
            ee::s01::f_00145c38__generated,
            0x0014_5c38
        ),
        (
            cs_fk_00146d98,
            CS_PREV_00146D98,
            ee::s01::OVERRIDE_00146D98,
            ee::s01::f_00146d98__generated,
            0x0014_6d98
        ),
        (
            cs_fk_0014dc80,
            CS_PREV_0014DC80,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated,
            0x0014_dc80
        ),
        (
            cs_fk_0014dd58,
            CS_PREV_0014DD58,
            ee::s01::OVERRIDE_0014DD58,
            ee::s01::f_0014dd58__generated,
            0x0014_dd58
        ),
        (
            cs_fk_00181090,
            CS_PREV_00181090,
            ee::s02::OVERRIDE_00181090,
            ee::s02::f_00181090__generated,
            0x0018_1090
        ),
        (
            cs_fk_001828c0,
            CS_PREV_001828C0,
            ee::s02::OVERRIDE_001828C0,
            ee::s02::f_001828c0__generated,
            0x0018_28c0
        ),
        (
            cs_fk_00183238,
            CS_PREV_00183238,
            ee::s02::OVERRIDE_00183238,
            ee::s02::f_00183238__generated,
            0x0018_3238
        ),
        (
            cs_fk_00183a98,
            CS_PREV_00183A98,
            ee::s02::OVERRIDE_00183A98,
            ee::s02::f_00183a98__generated,
            0x0018_3a98
        ),
        (
            cs_fk_00185a18,
            CS_PREV_00185A18,
            ee::s02::OVERRIDE_00185A18,
            ee::s02::f_00185a18__generated,
            0x0018_5a18
        ),
        (
            cs_fk_00186610,
            CS_PREV_00186610,
            ee::s02::OVERRIDE_00186610,
            ee::s02::f_00186610__generated,
            0x0018_6610
        ),
        (
            cs_fk_00188ee8,
            CS_PREV_00188EE8,
            ee::s02::OVERRIDE_00188EE8,
            ee::s02::f_00188ee8__generated,
            0x0018_8ee8
        ),
        (
            cs_fk_0018a258,
            CS_PREV_0018A258,
            ee::s02::OVERRIDE_0018A258,
            ee::s02::f_0018a258__generated,
            0x0018_a258
        ),
        (
            cs_fk_0018c0e8,
            CS_PREV_0018C0E8,
            ee::s02::OVERRIDE_0018C0E8,
            ee::s02::f_0018c0e8__generated,
            0x0018_c0e8
        ),
        (
            cs_fk_0018c658,
            CS_PREV_0018C658,
            ee::s02::OVERRIDE_0018C658,
            ee::s02::f_0018c658__generated,
            0x0018_c658
        ),
        (
            cs_fk_0018d240,
            CS_PREV_0018D240,
            ee::s02::OVERRIDE_0018D240,
            ee::s02::f_0018d240__generated,
            0x0018_d240
        ),
        (
            cs_fk_0018d7f0,
            CS_PREV_0018D7F0,
            ee::s02::OVERRIDE_0018D7F0,
            ee::s02::f_0018d7f0__generated,
            0x0018_d7f0
        ),
        (
            cs_fk_0018eca0,
            CS_PREV_0018ECA0,
            ee::s02::OVERRIDE_0018ECA0,
            ee::s02::f_0018eca0__generated,
            0x0018_eca0
        ),
        (
            cs_fk_00190858,
            CS_PREV_00190858,
            ee::s02::OVERRIDE_00190858,
            ee::s02::f_00190858__generated,
            0x0019_0858
        ),
        (
            cs_fk_00191360,
            CS_PREV_00191360,
            ee::s02::OVERRIDE_00191360,
            ee::s02::f_00191360__generated,
            0x0019_1360
        ),
        (
            cs_fk_00192d00,
            CS_PREV_00192D00,
            ee::s02::OVERRIDE_00192D00,
            ee::s02::f_00192d00__generated,
            0x0019_2d00
        ),
        (
            cs_fk_00194738,
            CS_PREV_00194738,
            ee::s02::OVERRIDE_00194738,
            ee::s02::f_00194738__generated,
            0x0019_4738
        ),
        (
            cs_fk_00194a60,
            CS_PREV_00194A60,
            ee::s02::OVERRIDE_00194A60,
            ee::s02::f_00194a60__generated,
            0x0019_4a60
        ),
        (
            cs_fk_00195498,
            CS_PREV_00195498,
            ee::s02::OVERRIDE_00195498,
            ee::s02::f_00195498__generated,
            0x0019_5498
        ),
        (
            cs_fk_00196b90,
            CS_PREV_00196B90,
            ee::s02::OVERRIDE_00196B90,
            ee::s02::f_00196b90__generated,
            0x0019_6b90
        ),
        (
            cs_fk_00198db8,
            CS_PREV_00198DB8,
            ee::s03::OVERRIDE_00198DB8,
            ee::s03::f_00198db8__generated,
            0x0019_8db8
        ),
        (
            cs_fk_001a0708,
            CS_PREV_001A0708,
            ee::s03::OVERRIDE_001A0708,
            ee::s03::f_001a0708__generated,
            0x001a_0708
        ),
        (
            cs_fk_001a3218,
            CS_PREV_001A3218,
            ee::s03::OVERRIDE_001A3218,
            ee::s03::f_001a3218__generated,
            0x001a_3218
        ),
        (
            cs_fk_001a86e8,
            CS_PREV_001A86E8,
            ee::s03::OVERRIDE_001A86E8,
            ee::s03::f_001a86e8__generated,
            0x001a_86e8
        ),
        (
            cs_fk_001b3f78,
            CS_PREV_001B3F78,
            ee::s03::OVERRIDE_001B3F78,
            ee::s03::f_001b3f78__generated,
            0x001b_3f78
        ),
        (
            cs_fk_001bfbb8,
            CS_PREV_001BFBB8,
            ee::s03::OVERRIDE_001BFBB8,
            ee::s03::f_001bfbb8__generated,
            0x001b_fbb8
        ),
        (
            cs_fk_001d1128,
            CS_PREV_001D1128,
            ee::s04::OVERRIDE_001D1128,
            ee::s04::f_001d1128__generated,
            0x001d_1128
        ),
        (
            cs_fk_001d4bc8,
            CS_PREV_001D4BC8,
            ee::s04::OVERRIDE_001D4BC8,
            ee::s04::f_001d4bc8__generated,
            0x001d_4bc8
        ),
        (
            cs_fk_001f3ff8,
            CS_PREV_001F3FF8,
            ee::s04::OVERRIDE_001F3FF8,
            ee::s04::f_001f3ff8__generated,
            0x001f_3ff8
        ),
        (
            cs_fk_001f54b0,
            CS_PREV_001F54B0,
            ee::s04::OVERRIDE_001F54B0,
            ee::s04::f_001f54b0__generated,
            0x001f_54b0
        ),
        (
            cs_fk_00232720,
            CS_PREV_00232720,
            ee::s06::OVERRIDE_00232720,
            ee::s06::f_00232720__generated,
            0x0023_2720
        ),
        (
            cs_fk_00232738,
            CS_PREV_00232738,
            ee::s06::OVERRIDE_00232738,
            ee::s06::f_00232738__generated,
            0x0023_2738
        ),
        (
            cs_fk_00316ef8,
            CS_PREV_00316EF8,
            ee::s10::OVERRIDE_00316EF8,
            ee::s10::f_00316ef8__generated,
            0x0031_6ef8
        ),
        (
            cs_fk_00317d70,
            CS_PREV_00317D70,
            ee::s10::OVERRIDE_00317D70,
            ee::s10::f_00317d70__generated,
            0x0031_7d70
        ),
    );

    /// Arm the fakes and give each callee a random call mask (none, all, or
    /// random bits, by seed and callee).
    fn cs_arm(c: &mut Cpu, r: &mut Rng, seed: u32) {
        cs_install_fakes();
        c.bus.write32(CS_CTRL, CS_MAGIC);
        for i in 0..CS_ADDRS.len() as u32 {
            let z = match (seed / 5 + i) % 5 {
                0 | 1 => 0,
                2 => u32::MAX,
                _ => r.next_u32(),
            };
            c.bus.write32(CS_CTRL + 0x100 + 4 * i, z);
        }
    }

    /// State numbers whose jump-table arms call only slotted callees (the
    /// others reach constructors without an override slot, which cannot be
    /// faked), the immediate-return arms, and out-of-range numbers.
    const CS_STATES: [u32; 48] = [
        3, 4, 5, 6, 7, 8, 10, 14, 15, 16, 17, 18, 19, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34,
        35, 36, 37, 38, 39, 40, 41, 42, 45, 46, 47, 48, 49, 50, 51, 52, 53, 54, 55, 56, 57, 58, 60,
        61,
    ];

    /// The fixture: the arm picked by `seed` (and the sub-state in `a2`), the
    /// byte at 0x535c11 that some arms test, random flow objects.
    fn cs_fixture(c: &mut Cpu, seed: u32, salt: u64, calls: u32) {
        let mut r = machine(c, seed, salt, calls);
        crate::difftest::elf_image(c);
        cs_arm(c, &mut r, seed);
        let n = CS_STATES.len() as u32;
        let state = CS_STATES[(seed % n) as usize];
        let sub = [0u32, 1, 2, 3, 5, 9, 12, 0x1c, 0x20, 0x24][((seed / n) % 10) as usize];
        c.bus
            .write8(0x0053_5c11, [0u8, 1, 2, 0xff][((seed / 7) % 4) as usize]);
        let (this, flow) = (DATA + 0x30_0000, DATA + 0x30_1000);
        fill(c, &mut r, this, 0x40);
        fill(c, &mut r, flow, 0x40);
        c.bus.write32(flow + 0xc, state);
        c.g[A0][0] = sx(this);
        c.g[A1][0] = sx(flow);
        c.g[A2][0] = sub as u64;
        c.pc = 0x001a_0830;
    }

    /// Several distinct paths (cycle totals) are taken over the seeds.
    #[test]
    fn feui_custom_create_state_paths() {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..480 {
            let mut c = crate::difftest::fresh();
            cs_fixture(&mut c, seed, 0x1a0830, 0);
            let before = c.cycles;
            crate::difftest::run_generated(&mut c, ee::s03::f_001a0830__generated);
            seen.insert(c.cycles - before);
        }
        assert!(seen.len() >= 12, "only {} paths: {seen:?}", seen.len());
    }

    // FEModule_LoadAnimData: the file set, allocator, data source, anim map callees.
}
