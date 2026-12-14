//! `src/fe/ovstateenterlodge.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::call_ptr;
use crate::call::guest;

use crate::call::Callee;

use crate::events::back_edge_unwinds;
use crate::events::deliver_event_here;
use crate::events::event_due;

use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[(
    0x001f_7958,
    ov_screen_top_times_init,
    "OVScreenTopTimes_Init",
)];

// ---------------------------------------------------------------------------
// Callees (address + the generated shard function, which dispatches through
// its override slot). Entries for calls that the generator emitted as
// `call_indirect` are kept for reference next to the `call_ptr` sites.

#[allow(dead_code)]
pub(crate) mod callee {}

/// Cross-shard direct calls the generator emitted as `call_indirect`.
pub(crate) mod table {}

// ---------------------------------------------------------------------------
// Front-end screens.

// ---------------------------------------------------------------------------
// `cOVStateOverlay_Shutdown` (0x20a430): stop the overlay's cut scene, close
// its PDA template, find and shut down its UI state, then run the base
// shutdown.

// ---------------------------------------------------------------------------
// OVScreenTopTimes_OnActivate.

/// `void OVScreenTopTimes_Init(cOVScreenTopTimes* self)` (0x001f7958): builds the
/// "top times" pause overlay. Adds the two UI screens (title and list), runs the
/// overlay base init, then fills the header text from the current event type
/// (`0x535bc8+0x4a`: peak events use their name text, event 5 a formatted track
/// name, others the track name plus the mode name from `0x535bc8+0x48`), shows or
/// hides the full/short layout objects by mode, and writes five rows of
/// score-holder name, owner and score (min:sec format in the full layout). Ends
/// with the front-end confirmation sound. Every register, cycle and call is kept
/// as in the generated body (its straight conversion: calls through `call_ptr`,
/// the mode and event jump tables as `match`).
pub fn ov_screen_top_times_init(c: &mut Cpu) {
    if c.pc != 0x001f7958 {
        return ov_screen_top_times_init_resume(c);
    }
    guest(c, |c| 'l_1f7958: loop {
        'b_1f79c8: {
            c.cycles += 24;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x220));
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x1f0));
            c.g[S2][0] = c.g[A0][0];
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x210));
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x200));
            c.g[A0][0] = 0x470000;
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x1e0));
            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0xaf0));
            c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x1d0));
            c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x1c0));
            c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x1b0));
            c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x1a0));
            c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x190));
            c.sd((c.g[SP][0] as u32).wrapping_add(0x180), c.g[RA][0]);
            c.sw((c.g[S2][0] as u32).wrapping_add(0xa0), 0u64);
            c.g[RA][0] = sx(0x001f799c);
            c.g[S0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x10));
            call_ptr(c, 0x00317670, 0x001f799c)?;
            c.g[A0][0] = c.g[S0][0];
            c.g[A2][0] = c.g[V0][0];
            c.g[A1][0] = c.g[S2][0];
            c.g[RA][0] = sx(0x001f79b0);
            c.g[A3][0] = 0u64;
            call_ptr(c, 0x00397cc0, 0x001f79b0)?;
            let t = c.g[V0][0] == 0u64;
            c.sw((c.g[S2][0] as u32).wrapping_add(0x40), c.g[V0][0]);
            if t {
                break 'b_1f79c8;
            } else {
                c.cycles += 4;
                c.g[A0][0] = c.g[V0][0];
                c.g[A1][0] = 0u64;
                c.g[RA][0] = sx(0x001f79c8);
                c.g[A2][0] = 0u64;
                call_ptr(c, 0x0039c870, 0x001f79c8)?;
                break 'b_1f79c8;
            }
        }
        'b_1f7a00: {
            c.cycles += 11;
            c.g[A0][0] = 0x470000;
            c.g[S0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x10));
            c.g[RA][0] = sx(0x001f79d8);
            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1c88));
            call_ptr(c, 0x00317670, 0x001f79d8)?;
            c.g[A0][0] = c.g[S0][0];
            c.g[A2][0] = c.g[V0][0];
            c.g[A1][0] = c.g[S2][0];
            c.g[RA][0] = sx(0x001f79ec);
            c.g[A3][0] = 0u64;
            call_ptr(c, 0x00397cc0, 0x001f79ec)?;
            let t = c.g[V0][0] == 0u64;
            c.g[A0][0] = c.g[V0][0];
            if t {
                break 'b_1f7a00;
            } else {
                c.cycles += 3;
                c.g[A1][0] = 0u64;
                c.g[RA][0] = sx(0x001f7a00);
                c.g[A2][0] = 0u64;
                call_ptr(c, 0x0039c870, 0x001f7a00)?;
                break 'b_1f7a00;
            }
        }
        'b_1f7b90: {
            'b_1f7acc: {
                'b_1f7a90: {
                    c.cycles += 22;
                    c.g[V0][0] = 0x1;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x001f7a10);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x170), c.g[V0][0]);
                    call_ptr(c, 0x0020a380, 0x001f7a10)?;
                    c.g[RA][0] = sx(0x001f7a18);
                    call_ptr(c, 0x0014dc80, 0x001f7a18)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x001f7a24);
                    c.g[A1][0] = 0u64;
                    call_ptr(c, 0x0014dd58, 0x001f7a24)?;
                    c.g[RA][0] = sx(0x001f7a2c);
                    c.g[S4][0] = c.g[V0][0];
                    call_ptr(c, 0x0014dc80, 0x001f7a2c)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x001f7a38);
                    c.g[A1][0] = 0x8;
                    call_ptr(c, 0x0014dd58, 0x001f7a38)?;
                    c.g[S5][0] = c.g[V0][0];
                    c.g[V1][0] = 0x5;
                    c.g[V0][0] = 0x530000;
                    c.g[S6][0] = c.g[V0][0];
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x5bc8));
                    c.g[A0][0] = c.lb((c.g[V0][0] as u32).wrapping_add(0x4a));
                    let t = c.g[A0][0] == c.g[V1][0];
                    c.g[A1][0] = c.lb((c.g[V0][0] as u32).wrapping_add(0x48));
                    if t {
                        break 'b_1f7a90;
                    } else {
                        c.cycles += 3;
                        c.g[V0][0] = ((c.g[A0][0] as i64) < 5i64) as u64;
                        let t = c.g[V0][0] != 0u64;
                        c.g[V0][0] = (c.g[A1][0] < 0x6u64) as u64;
                        if t {
                            break 'b_1f7acc;
                        } else {
                            c.cycles += 3;
                            c.g[V0][0] = ((c.g[A0][0] as i64) < 12i64) as u64;
                            let t = c.g[V0][0] == 0u64;
                            c.g[V0][0] = (c.g[A1][0] < 0x6u64) as u64;
                            if t {
                                break 'b_1f7acc;
                            } else {
                                c.cycles += 8;
                                c.g[RA][0] = sx(0x001f7a78);
                                c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
                                Callee {
                                    addr: 0x001fd190,
                                    f: ee::s04::FE_GetEventNameText,
                                }
                                .call(c, 0x001f7a78)?;
                                c.g[S4][0] = c.g[S0][0];
                                c.g[A1][0] = c.g[V0][0];
                                c.g[RA][0] = sx(0x001f7a88);
                                c.g[A0][0] = c.g[S0][0];
                                call_ptr(c, 0x002c2508, 0x001f7a88)?;
                                let t = true;
                                c.g[A0][0] = 0x470000;
                                if t {
                                    break 'b_1f7b90;
                                } else {
                                    break 'b_1f7a90;
                                }
                            }
                        }
                    }
                }
                c.cycles += 15;
                c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x150));
                c.g[A1][0] = 0x470000;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0xae0));
                c.g[RA][0] = sx(0x001f7aa4);
                c.g[A0][0] = c.g[S0][0];
                call_ptr(c, 0x002c2540, 0x001f7aa4)?;
                c.g[A0][0] = c.g[S4][0];
                c.g[RA][0] = sx(0x001f7ab0);
                c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
                call_ptr(c, 0x00144bf0, 0x001f7ab0)?;
                c.g[S4][0] = c.g[S1][0];
                c.g[A1][0] = c.g[S0][0];
                c.g[A2][0] = c.g[V0][0];
                c.g[RA][0] = sx(0x001f7ac4);
                c.g[A0][0] = c.g[S1][0];
                call_ptr(c, 0x002c26d0, 0x001f7ac4)?;
                let t = true;
                c.g[A0][0] = 0x470000;
                if t {
                    break 'b_1f7b90;
                } else {
                    break 'b_1f7acc;
                }
            }
            'b_1f7b54: {
                c.cycles += 2;
                let t = c.g[V0][0] == 0u64;
                c.g[S3][0] = 0u64;
                if t {
                    break 'b_1f7b54;
                } else {
                    'b_1f7b2c: {
                        'b_1f7b20: {
                            'b_1f7b10: {
                                'b_1f7b00: {
                                    c.cycles += 7;
                                    c.g[V0][0] = 0x470000;
                                    c.g[V1][0] = sx((c.g[A1][0] as u32) << 2);
                                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0xaa0));
                                    c.g[V1][0] =
                                        sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                                    let t = c.g[A0][0] as u32;
                                    match t {
                                        0x001f7958 => {
                                            if event_due(c) {
                                                deliver_event_here(c, 0x001f7958);
                                            }
                                            continue 'l_1f7958;
                                        }
                                        0x001f7af0 => {
                                            c.cycles += 4;
                                            c.g[V0][0] =
                                                c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                                            c.g[A0][0] = 0x470000;
                                            let t = true;
                                            c.g[A0][0] =
                                                sx((c.g[A0][0] as u32).wrapping_sub(0x1ab8));
                                            if t {
                                                break 'b_1f7b2c;
                                            } else {
                                                break 'b_1f7b00;
                                            }
                                        }
                                        0x001f7b00 => {
                                            break 'b_1f7b00;
                                        }
                                        0x001f7b10 => {
                                            break 'b_1f7b10;
                                        }
                                        0x001f7b20 => {
                                            break 'b_1f7b20;
                                        }
                                        0x001f7b54 => {
                                            break 'b_1f7b54;
                                        }
                                        _ => {
                                            c.jump_out(t, 0x001f7958, 0x001f7e68);
                                            return Ok(());
                                        }
                                    }
                                }
                                c.cycles += 4;
                                c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                                c.g[A0][0] = 0x470000;
                                let t = true;
                                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1c68));
                                if t {
                                    break 'b_1f7b2c;
                                } else {
                                    break 'b_1f7b10;
                                }
                            }
                            c.cycles += 4;
                            c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                            c.g[A0][0] = 0x470000;
                            let t = true;
                            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1c58));
                            if t {
                                break 'b_1f7b2c;
                            } else {
                                break 'b_1f7b20;
                            }
                        }
                        c.cycles += 3;
                        c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                        c.g[A0][0] = 0x470000;
                        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1c40));
                        break 'b_1f7b2c;
                    }
                    c.cycles += 10;
                    c.g[S0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8c));
                    c.g[S1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0x20));
                    c.g[RA][0] = sx(0x001f7b40);
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    call_ptr(c, 0x00317670, 0x001f7b40)?;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x24));
                    c.g[A0][0] = c.g[S0][0];
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x001f7b50);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, t, 0x001f7b50)?;
                    c.g[S3][0] = c.g[V0][0];
                    break 'b_1f7b54;
                }
            }
            c.cycles += 15;
            c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x150));
            c.g[A1][0] = 0x4a0000;
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2400));
            c.g[RA][0] = sx(0x001f7b68);
            c.g[A0][0] = c.g[S0][0];
            call_ptr(c, 0x002c2540, 0x001f7b68)?;
            c.g[A0][0] = c.g[S4][0];
            c.g[RA][0] = sx(0x001f7b74);
            c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
            call_ptr(c, 0x00144bf0, 0x001f7b74)?;
            c.g[S4][0] = c.g[S1][0];
            c.g[A1][0] = c.g[S0][0];
            c.g[A2][0] = c.g[V0][0];
            c.g[A3][0] = c.g[S3][0];
            c.g[RA][0] = sx(0x001f7b8c);
            c.g[A0][0] = c.g[S1][0];
            call_ptr(c, 0x002c26d0, 0x001f7b8c)?;
            c.g[A0][0] = 0x470000;
            break 'b_1f7b90;
        }
        'b_1f7ca4: {
            'b_1f7c38: {
                'b_1f7bc8: {
                    c.cycles += 12;
                    c.g[RA][0] = sx(0x001f7b98);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0xad0));
                    call_ptr(c, 0x00317670, 0x001f7b98)?;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x001f7ba4);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x001f7ba4)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x001f7bb0);
                    c.g[A1][0] = c.g[S4][0];
                    call_ptr(c, 0x003a0e90, 0x001f7bb0)?;
                    c.g[V0][0] = sx((c.g[S6][0] as u32).wrapping_add(0x5bc8));
                    c.g[V1][0] = c.lb((c.g[V0][0] as u32).wrapping_add(0x48));
                    let t = c.g[V1][0] == 0u64;
                    c.g[V0][0] = 0x5;
                    if t {
                        break 'b_1f7bc8;
                    } else {
                        c.cycles += 2;
                        if c.g[V1][0] != c.g[V0][0] {
                            c.g[A1][0] = 0x4a0000;
                            break 'b_1f7c38;
                        } else {
                            break 'b_1f7bc8;
                        }
                    }
                }
                c.cycles += 28;
                c.g[A1][0] = 0x4a0000;
                c.g[A0][0] = c.g[S2][0];
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2408));
                c.g[RA][0] = sx(0x001f7bdc);
                c.g[S0][0] = 0x470000;
                call_ptr(c, 0x0039e948, 0x001f7bdc)?;
                c.g[S1][0] = 0x470000;
                c.g[A1][0] = 0x4a0000;
                c.g[A0][0] = c.g[S2][0];
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2410));
                c.g[RA][0] = sx(0x001f7bf4);
                c.g[S4][0] = c.g[S0][0];
                call_ptr(c, 0x0039e8b8, 0x001f7bf4)?;
                c.g[S3][0] = c.g[S1][0];
                c.g[A1][0] = 0x470000;
                c.g[A0][0] = c.g[S2][0];
                c.g[RA][0] = sx(0x001f7c08);
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0xac0));
                call_ptr(c, 0x0039e948, 0x001f7c08)?;
                c.g[A1][0] = 0x470000;
                c.g[A0][0] = c.g[S2][0];
                c.g[RA][0] = sx(0x001f7c18);
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0xab0));
                call_ptr(c, 0x0039e8b8, 0x001f7c18)?;
                c.g[A0][0] = c.g[S2][0];
                c.g[RA][0] = sx(0x001f7c24);
                c.g[A1][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x1608));
                call_ptr(c, 0x0039e948, 0x001f7c24)?;
                c.g[A0][0] = c.g[S2][0];
                c.g[RA][0] = sx(0x001f7c30);
                c.g[A1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x1618));
                call_ptr(c, 0x0039e8b8, 0x001f7c30)?;
                let t = true;
                c.g[A1][0] = 0x4a0000;
                if t {
                    break 'b_1f7ca4;
                } else {
                    break 'b_1f7c38;
                }
            }
            c.cycles += 27;
            c.g[A0][0] = c.g[S2][0];
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2408));
            c.g[RA][0] = sx(0x001f7c48);
            c.g[S0][0] = 0x470000;
            call_ptr(c, 0x0039e8b8, 0x001f7c48)?;
            c.g[S1][0] = 0x470000;
            c.g[A1][0] = 0x4a0000;
            c.g[A0][0] = c.g[S2][0];
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2410));
            c.g[RA][0] = sx(0x001f7c60);
            c.g[S4][0] = c.g[S0][0];
            call_ptr(c, 0x0039e948, 0x001f7c60)?;
            c.g[S3][0] = c.g[S1][0];
            c.g[A1][0] = 0x470000;
            c.sw((c.g[SP][0] as u32).wrapping_add(0x170), 0u64);
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0xac0));
            c.g[RA][0] = sx(0x001f7c78);
            c.g[A0][0] = c.g[S2][0];
            call_ptr(c, 0x0039e8b8, 0x001f7c78)?;
            c.g[A1][0] = 0x470000;
            c.g[A0][0] = c.g[S2][0];
            c.g[RA][0] = sx(0x001f7c88);
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0xab0));
            call_ptr(c, 0x0039e948, 0x001f7c88)?;
            c.g[A0][0] = c.g[S2][0];
            c.g[RA][0] = sx(0x001f7c94);
            c.g[A1][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x1608));
            call_ptr(c, 0x0039e8b8, 0x001f7c94)?;
            c.g[A0][0] = c.g[S2][0];
            c.g[RA][0] = sx(0x001f7ca0);
            c.g[A1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x1618));
            call_ptr(c, 0x0039e948, 0x001f7ca0)?;
            c.g[A1][0] = 0x4a0000;
            break 'b_1f7ca4;
        }
        'b_1f7cf8: {
            c.cycles += 14;
            c.g[A0][0] = c.g[S2][0];
            c.g[RA][0] = sx(0x001f7cb0);
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2418));
            call_ptr(c, 0x0039e948, 0x001f7cb0)?;
            c.g[A1][0] = 0x4a0000;
            c.g[A0][0] = c.g[S2][0];
            c.g[RA][0] = sx(0x001f7cc0);
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2420));
            call_ptr(c, 0x0039e948, 0x001f7cc0)?;
            c.g[A1][0] = 0x4a0000;
            c.g[A0][0] = c.g[S2][0];
            c.g[RA][0] = sx(0x001f7cd0);
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2090));
            call_ptr(c, 0x0039e948, 0x001f7cd0)?;
            c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x9f0));
            if c.g[V0][0] == 0u64 {
                c.g[S3][0] = 0x1;
                break 'b_1f7cf8;
            } else {
                c.cycles += 7;
                c.g[A1][0] = sx((c.g[S4][0] as u32).wrapping_sub(0x1608));
                c.g[RA][0] = sx(0x001f7ce8);
                c.g[A0][0] = c.g[S2][0];
                call_ptr(c, 0x0039e8b8, 0x001f7ce8)?;
                c.g[A1][0] = sx((c.g[S3][0] as u32).wrapping_sub(0x1618));
                c.g[RA][0] = sx(0x001f7cf4);
                c.g[A0][0] = c.g[S2][0];
                call_ptr(c, 0x0039e8b8, 0x001f7cf4)?;
                c.g[S3][0] = 0x1;
                break 'b_1f7cf8;
            }
        }
        c.cycles += 6;
        c.g[FP][0] = 0x4a0000;
        c.g[S7][0] = 0x4a0000;
        c.g[S4][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
        c.g[S6][0] = 0x4a0000;
        c.g[V1][0] = 0x4a0000;
        'l_1f7d10: loop {
            'b_1f7e0c: {
                'b_1f7df0: {
                    c.cycles += 47;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x2428));
                    c.g[RA][0] = sx(0x001f7d20);
                    c.g[A2][0] = c.g[S3][0];
                    call_ptr(c, 0x00417828, 0x001f7d20)?;
                    c.g[S1][0] = sx((c.g[S3][0] as u32).wrapping_sub(0x1));
                    c.g[RA][0] = sx(0x001f7d2c);
                    c.g[A0][0] = c.g[SP][0];
                    call_ptr(c, 0x00317670, 0x001f7d2c)?;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x001f7d38);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x001f7d38)?;
                    c.g[S0][0] = c.g[V0][0];
                    c.g[A0][0] = c.g[S5][0];
                    c.g[RA][0] = sx(0x001f7d48);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x00155208, 0x001f7d48)?;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x001f7d54);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x003a0c50, 0x001f7d54)?;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A2][0] = c.g[S3][0];
                    c.g[RA][0] = sx(0x001f7d64);
                    c.g[A1][0] = sx((c.g[FP][0] as u32).wrapping_add(0x2430));
                    call_ptr(c, 0x00417828, 0x001f7d64)?;
                    c.g[RA][0] = sx(0x001f7d6c);
                    c.g[A0][0] = c.g[SP][0];
                    call_ptr(c, 0x00317670, 0x001f7d6c)?;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x001f7d78);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x001f7d78)?;
                    c.g[S0][0] = c.g[V0][0];
                    c.g[A0][0] = c.g[S5][0];
                    c.g[RA][0] = sx(0x001f7d88);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x00155190, 0x001f7d88)?;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x001f7d94);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x003a0c50, 0x001f7d94)?;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = sx((c.g[S7][0] as u32).wrapping_add(0x2438));
                    c.g[RA][0] = sx(0x001f7da4);
                    c.g[A2][0] = c.g[S3][0];
                    call_ptr(c, 0x00417828, 0x001f7da4)?;
                    c.g[RA][0] = sx(0x001f7dac);
                    c.g[A0][0] = c.g[SP][0];
                    call_ptr(c, 0x00317670, 0x001f7dac)?;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x001f7db8);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x001f7db8)?;
                    c.g[S0][0] = c.g[V0][0];
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x170));
                    c.g[V0][0] = 0x1;
                    let t = c.g[V1][0] != c.g[V0][0];
                    c.g[A1][0] = c.g[S1][0];
                    if t {
                        break 'b_1f7df0;
                    } else {
                        c.cycles += 9;
                        c.g[RA][0] = sx(0x001f7dd4);
                        c.g[A0][0] = c.g[S5][0];
                        call_ptr(c, 0x00155130, 0x001f7dd4)?;
                        c.g[RA][0] = sx(0x001f7ddc);
                        c.g[A0][0] = c.g[V0][0];
                        call_ptr(c, 0x0020a1a8, 0x001f7ddc)?;
                        c.g[A1][0] = c.g[V0][0];
                        c.g[RA][0] = sx(0x001f7de8);
                        c.g[A0][0] = c.g[S4][0];
                        call_ptr(c, 0x00417828, 0x001f7de8)?;
                        let t = true;
                        c.g[A0][0] = c.g[S0][0];
                        if t {
                            break 'b_1f7e0c;
                        } else {
                            break 'b_1f7df0;
                        }
                    }
                }
                c.cycles += 7;
                c.g[RA][0] = sx(0x001f7df8);
                c.g[A0][0] = c.g[S5][0];
                call_ptr(c, 0x00155130, 0x001f7df8)?;
                c.g[A2][0] = c.g[V0][0];
                c.g[A0][0] = c.g[S4][0];
                c.g[RA][0] = sx(0x001f7e08);
                c.g[A1][0] = sx((c.g[S6][0] as u32).wrapping_add(0x2138));
                call_ptr(c, 0x00417828, 0x001f7e08)?;
                c.g[A0][0] = c.g[S0][0];
                break 'b_1f7e0c;
            }
            c.cycles += 6;
            c.g[RA][0] = sx(0x001f7e14);
            c.g[A1][0] = c.g[S4][0];
            call_ptr(c, 0x003a0c50, 0x001f7e14)?;
            c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
            c.g[V0][0] = ((c.g[S3][0] as i64) < 6i64) as u64;
            let t = c.g[V0][0] != 0u64;
            c.g[V1][0] = 0x4a0000;
            if t {
                if event_due(c) {
                    deliver_event_here(c, 0x001f7d10);
                }
                continue 'l_1f7d10;
            } else {
                c.cycles += 17;
                c.g[RA][0] = sx(0x001f7e2c);
                call_ptr(c, 0x0028b180, 0x001f7e2c)?;
                c.g[A0][0] = c.g[V0][0];
                c.g[RA][0] = sx(0x001f7e38);
                c.g[A1][0] = 0xe;
                call_ptr(c, 0x00294f78, 0x001f7e38)?;
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x210));
                c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x200));
                c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x1f0));
                c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x1e0));
                c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x1d0));
                c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x1c0));
                c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x1b0));
                c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x1a0));
                c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x190));
                c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x180));
                let t = c.g[RA][0] as u32;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x220));
                c.pc = t;
                return Ok(());
            }
        }
    });
}

/// Native resume of `ov_screen_top_times_init` (converted from the `entries` body): any entry
/// other than 0x001f7958, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn ov_screen_top_times_init_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x001f7958 => {
                    c.cycles += 24;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x220));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x1f0));
                    c.g[S2][0] = c.g[A0][0];
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x210));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x200));
                    c.g[A0][0] = 0x470000;
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x1e0));
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0xaf0));
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x1d0));
                    c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x1c0));
                    c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x1b0));
                    c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x1a0));
                    c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x190));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x180), c.g[RA][0]);
                    c.sw((c.g[S2][0] as u32).wrapping_add(0xa0), 0u64);
                    c.g[RA][0] = sx(0x001f799c);
                    c.g[S0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x10));
                    call_ptr(c, 0x00317670, 0x001f799c)?;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A2][0] = c.g[V0][0];
                    c.g[A1][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x001f79b0);
                    c.g[A3][0] = 0u64;
                    call_ptr(c, 0x00397cc0, 0x001f79b0)?;
                    let t = c.g[V0][0] == 0u64;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x40), c.g[V0][0]);
                    if t {
                        pc = 0x001f79c8;
                        continue;
                    }
                    pc = 0x001f79b8;
                    continue;
                }
                0x001f79b8 => {
                    c.cycles += 4;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[A1][0] = 0u64;
                    c.g[RA][0] = sx(0x001f79c8);
                    c.g[A2][0] = 0u64;
                    call_ptr(c, 0x0039c870, 0x001f79c8)?;
                    pc = 0x001f79c8;
                    continue;
                }
                0x001f79c8 => {
                    c.cycles += 11;
                    c.g[A0][0] = 0x470000;
                    c.g[S0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x10));
                    c.g[RA][0] = sx(0x001f79d8);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1c88));
                    call_ptr(c, 0x00317670, 0x001f79d8)?;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A2][0] = c.g[V0][0];
                    c.g[A1][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x001f79ec);
                    c.g[A3][0] = 0u64;
                    call_ptr(c, 0x00397cc0, 0x001f79ec)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A0][0] = c.g[V0][0];
                    if t {
                        pc = 0x001f7a00;
                        continue;
                    }
                    pc = 0x001f79f4;
                    continue;
                }
                0x001f79f4 => {
                    c.cycles += 3;
                    c.g[A1][0] = 0u64;
                    c.g[RA][0] = sx(0x001f7a00);
                    c.g[A2][0] = 0u64;
                    call_ptr(c, 0x0039c870, 0x001f7a00)?;
                    pc = 0x001f7a00;
                    continue;
                }
                0x001f7a00 => {
                    c.cycles += 22;
                    c.g[V0][0] = 0x1;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x001f7a10);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x170), c.g[V0][0]);
                    call_ptr(c, 0x0020a380, 0x001f7a10)?;
                    c.g[RA][0] = sx(0x001f7a18);
                    call_ptr(c, 0x0014dc80, 0x001f7a18)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x001f7a24);
                    c.g[A1][0] = 0u64;
                    call_ptr(c, 0x0014dd58, 0x001f7a24)?;
                    c.g[RA][0] = sx(0x001f7a2c);
                    c.g[S4][0] = c.g[V0][0];
                    call_ptr(c, 0x0014dc80, 0x001f7a2c)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x001f7a38);
                    c.g[A1][0] = 0x8;
                    call_ptr(c, 0x0014dd58, 0x001f7a38)?;
                    c.g[S5][0] = c.g[V0][0];
                    c.g[V1][0] = 0x5;
                    c.g[V0][0] = 0x530000;
                    c.g[S6][0] = c.g[V0][0];
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x5bc8));
                    c.g[A0][0] = c.lb((c.g[V0][0] as u32).wrapping_add(0x4a));
                    let t = c.g[A0][0] == c.g[V1][0];
                    c.g[A1][0] = c.lb((c.g[V0][0] as u32).wrapping_add(0x48));
                    if t {
                        pc = 0x001f7a90;
                        continue;
                    }
                    pc = 0x001f7a58;
                    continue;
                }
                0x001f7a58 => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[A0][0] as i64) < 5i64) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = (c.g[A1][0] < 0x6u64) as u64;
                    if t {
                        pc = 0x001f7acc;
                        continue;
                    }
                    pc = 0x001f7a64;
                    continue;
                }
                0x001f7a64 => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[A0][0] as i64) < 12i64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = (c.g[A1][0] < 0x6u64) as u64;
                    if t {
                        pc = 0x001f7acc;
                        continue;
                    }
                    pc = 0x001f7a70;
                    continue;
                }
                0x001f7a70 => {
                    c.cycles += 8;
                    c.g[RA][0] = sx(0x001f7a78);
                    c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
                    Callee {
                        addr: 0x001fd190,
                        f: ee::s04::FE_GetEventNameText,
                    }
                    .call(c, 0x001f7a78)?;
                    c.g[S4][0] = c.g[S0][0];
                    c.g[A1][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x001f7a88);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x002c2508, 0x001f7a88)?;
                    let t = true;
                    c.g[A0][0] = 0x470000;
                    if t {
                        pc = 0x001f7b90;
                        continue;
                    }
                    pc = 0x001f7a90;
                    continue;
                }
                0x001f7a90 => {
                    c.cycles += 15;
                    c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x150));
                    c.g[A1][0] = 0x470000;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0xae0));
                    c.g[RA][0] = sx(0x001f7aa4);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x002c2540, 0x001f7aa4)?;
                    c.g[A0][0] = c.g[S4][0];
                    c.g[RA][0] = sx(0x001f7ab0);
                    c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
                    call_ptr(c, 0x00144bf0, 0x001f7ab0)?;
                    c.g[S4][0] = c.g[S1][0];
                    c.g[A1][0] = c.g[S0][0];
                    c.g[A2][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x001f7ac4);
                    c.g[A0][0] = c.g[S1][0];
                    call_ptr(c, 0x002c26d0, 0x001f7ac4)?;
                    let t = true;
                    c.g[A0][0] = 0x470000;
                    if t {
                        pc = 0x001f7b90;
                        continue;
                    }
                    pc = 0x001f7acc;
                    continue;
                }
                0x001f7acc => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[S3][0] = 0u64;
                    if t {
                        pc = 0x001f7b54;
                        continue;
                    }
                    pc = 0x001f7ad4;
                    continue;
                }
                0x001f7ad4 => {
                    c.cycles += 7;
                    c.g[V0][0] = 0x470000;
                    c.g[V1][0] = sx((c.g[A1][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0xaa0));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[A0][0] as u32;

                    pc = t;
                    continue;
                }
                0x001f7af0 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[A0][0] = 0x470000;
                    let t = true;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1ab8));
                    if t {
                        pc = 0x001f7b2c;
                        continue;
                    }
                    pc = 0x001f7b00;
                    continue;
                }
                0x001f7b00 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[A0][0] = 0x470000;
                    let t = true;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1c68));
                    if t {
                        pc = 0x001f7b2c;
                        continue;
                    }
                    pc = 0x001f7b10;
                    continue;
                }
                0x001f7b10 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[A0][0] = 0x470000;
                    let t = true;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1c58));
                    if t {
                        pc = 0x001f7b2c;
                        continue;
                    }
                    pc = 0x001f7b20;
                    continue;
                }
                0x001f7b20 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[A0][0] = 0x470000;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1c40));
                    pc = 0x001f7b2c;
                    continue;
                }
                0x001f7b2c => {
                    c.cycles += 10;
                    c.g[S0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8c));
                    c.g[S1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0x20));
                    c.g[RA][0] = sx(0x001f7b40);
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    call_ptr(c, 0x00317670, 0x001f7b40)?;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x24));
                    c.g[A0][0] = c.g[S0][0];
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x001f7b50);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, t, 0x001f7b50)?;
                    c.g[S3][0] = c.g[V0][0];
                    pc = 0x001f7b54;
                    continue;
                }
                0x001f7b54 => {
                    c.cycles += 15;
                    c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x150));
                    c.g[A1][0] = 0x4a0000;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2400));
                    c.g[RA][0] = sx(0x001f7b68);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x002c2540, 0x001f7b68)?;
                    c.g[A0][0] = c.g[S4][0];
                    c.g[RA][0] = sx(0x001f7b74);
                    c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
                    call_ptr(c, 0x00144bf0, 0x001f7b74)?;
                    c.g[S4][0] = c.g[S1][0];
                    c.g[A1][0] = c.g[S0][0];
                    c.g[A2][0] = c.g[V0][0];
                    c.g[A3][0] = c.g[S3][0];
                    c.g[RA][0] = sx(0x001f7b8c);
                    c.g[A0][0] = c.g[S1][0];
                    call_ptr(c, 0x002c26d0, 0x001f7b8c)?;
                    c.g[A0][0] = 0x470000;
                    pc = 0x001f7b90;
                    continue;
                }
                0x001f7b90 => {
                    c.cycles += 12;
                    c.g[RA][0] = sx(0x001f7b98);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0xad0));
                    call_ptr(c, 0x00317670, 0x001f7b98)?;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x001f7ba4);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x001f7ba4)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x001f7bb0);
                    c.g[A1][0] = c.g[S4][0];
                    call_ptr(c, 0x003a0e90, 0x001f7bb0)?;
                    c.g[V0][0] = sx((c.g[S6][0] as u32).wrapping_add(0x5bc8));
                    c.g[V1][0] = c.lb((c.g[V0][0] as u32).wrapping_add(0x48));
                    let t = c.g[V1][0] == 0u64;
                    c.g[V0][0] = 0x5;
                    if t {
                        pc = 0x001f7bc8;
                        continue;
                    }
                    pc = 0x001f7bc0;
                    continue;
                }
                0x001f7bc0 => {
                    c.cycles += 2;

                    if c.g[V1][0] != c.g[V0][0] {
                        c.g[A1][0] = 0x4a0000;
                        pc = 0x001f7c38;
                        continue;
                    }
                    pc = 0x001f7bc8;
                    continue;
                }
                0x001f7bc8 => {
                    c.cycles += 28;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2408));
                    c.g[RA][0] = sx(0x001f7bdc);
                    c.g[S0][0] = 0x470000;
                    call_ptr(c, 0x0039e948, 0x001f7bdc)?;
                    c.g[S1][0] = 0x470000;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2410));
                    c.g[RA][0] = sx(0x001f7bf4);
                    c.g[S4][0] = c.g[S0][0];
                    call_ptr(c, 0x0039e8b8, 0x001f7bf4)?;
                    c.g[S3][0] = c.g[S1][0];
                    c.g[A1][0] = 0x470000;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x001f7c08);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0xac0));
                    call_ptr(c, 0x0039e948, 0x001f7c08)?;
                    c.g[A1][0] = 0x470000;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x001f7c18);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0xab0));
                    call_ptr(c, 0x0039e8b8, 0x001f7c18)?;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x001f7c24);
                    c.g[A1][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x1608));
                    call_ptr(c, 0x0039e948, 0x001f7c24)?;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x001f7c30);
                    c.g[A1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x1618));
                    call_ptr(c, 0x0039e8b8, 0x001f7c30)?;
                    let t = true;
                    c.g[A1][0] = 0x4a0000;
                    if t {
                        pc = 0x001f7ca4;
                        continue;
                    }
                    pc = 0x001f7c38;
                    continue;
                }
                0x001f7c38 => {
                    c.cycles += 27;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2408));
                    c.g[RA][0] = sx(0x001f7c48);
                    c.g[S0][0] = 0x470000;
                    call_ptr(c, 0x0039e8b8, 0x001f7c48)?;
                    c.g[S1][0] = 0x470000;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2410));
                    c.g[RA][0] = sx(0x001f7c60);
                    c.g[S4][0] = c.g[S0][0];
                    call_ptr(c, 0x0039e948, 0x001f7c60)?;
                    c.g[S3][0] = c.g[S1][0];
                    c.g[A1][0] = 0x470000;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x170), 0u64);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0xac0));
                    c.g[RA][0] = sx(0x001f7c78);
                    c.g[A0][0] = c.g[S2][0];
                    call_ptr(c, 0x0039e8b8, 0x001f7c78)?;
                    c.g[A1][0] = 0x470000;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x001f7c88);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0xab0));
                    call_ptr(c, 0x0039e948, 0x001f7c88)?;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x001f7c94);
                    c.g[A1][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x1608));
                    call_ptr(c, 0x0039e8b8, 0x001f7c94)?;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x001f7ca0);
                    c.g[A1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x1618));
                    call_ptr(c, 0x0039e948, 0x001f7ca0)?;
                    c.g[A1][0] = 0x4a0000;
                    pc = 0x001f7ca4;
                    continue;
                }
                0x001f7ca4 => {
                    c.cycles += 14;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x001f7cb0);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2418));
                    call_ptr(c, 0x0039e948, 0x001f7cb0)?;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x001f7cc0);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2420));
                    call_ptr(c, 0x0039e948, 0x001f7cc0)?;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x001f7cd0);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2090));
                    call_ptr(c, 0x0039e948, 0x001f7cd0)?;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x9f0));

                    if c.g[V0][0] == 0u64 {
                        c.g[S3][0] = 0x1;
                        pc = 0x001f7cf8;
                        continue;
                    }
                    pc = 0x001f7cdc;
                    continue;
                }
                0x001f7cdc => {
                    c.cycles += 7;
                    c.g[A1][0] = sx((c.g[S4][0] as u32).wrapping_sub(0x1608));
                    c.g[RA][0] = sx(0x001f7ce8);
                    c.g[A0][0] = c.g[S2][0];
                    call_ptr(c, 0x0039e8b8, 0x001f7ce8)?;
                    c.g[A1][0] = sx((c.g[S3][0] as u32).wrapping_sub(0x1618));
                    c.g[RA][0] = sx(0x001f7cf4);
                    c.g[A0][0] = c.g[S2][0];
                    call_ptr(c, 0x0039e8b8, 0x001f7cf4)?;
                    c.g[S3][0] = 0x1;
                    pc = 0x001f7cf8;
                    continue;
                }
                0x001f7cf8 => {
                    c.cycles += 6;
                    c.g[FP][0] = 0x4a0000;
                    c.g[S7][0] = 0x4a0000;
                    c.g[S4][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
                    c.g[S6][0] = 0x4a0000;
                    c.g[V1][0] = 0x4a0000;
                    pc = 0x001f7d10;
                    continue;
                }
                0x001f7d10 => {
                    c.cycles += 47;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x2428));
                    c.g[RA][0] = sx(0x001f7d20);
                    c.g[A2][0] = c.g[S3][0];
                    call_ptr(c, 0x00417828, 0x001f7d20)?;
                    c.g[S1][0] = sx((c.g[S3][0] as u32).wrapping_sub(0x1));
                    c.g[RA][0] = sx(0x001f7d2c);
                    c.g[A0][0] = c.g[SP][0];
                    call_ptr(c, 0x00317670, 0x001f7d2c)?;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x001f7d38);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x001f7d38)?;
                    c.g[S0][0] = c.g[V0][0];
                    c.g[A0][0] = c.g[S5][0];
                    c.g[RA][0] = sx(0x001f7d48);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x00155208, 0x001f7d48)?;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x001f7d54);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x003a0c50, 0x001f7d54)?;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A2][0] = c.g[S3][0];
                    c.g[RA][0] = sx(0x001f7d64);
                    c.g[A1][0] = sx((c.g[FP][0] as u32).wrapping_add(0x2430));
                    call_ptr(c, 0x00417828, 0x001f7d64)?;
                    c.g[RA][0] = sx(0x001f7d6c);
                    c.g[A0][0] = c.g[SP][0];
                    call_ptr(c, 0x00317670, 0x001f7d6c)?;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x001f7d78);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x001f7d78)?;
                    c.g[S0][0] = c.g[V0][0];
                    c.g[A0][0] = c.g[S5][0];
                    c.g[RA][0] = sx(0x001f7d88);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x00155190, 0x001f7d88)?;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x001f7d94);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x003a0c50, 0x001f7d94)?;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = sx((c.g[S7][0] as u32).wrapping_add(0x2438));
                    c.g[RA][0] = sx(0x001f7da4);
                    c.g[A2][0] = c.g[S3][0];
                    call_ptr(c, 0x00417828, 0x001f7da4)?;
                    c.g[RA][0] = sx(0x001f7dac);
                    c.g[A0][0] = c.g[SP][0];
                    call_ptr(c, 0x00317670, 0x001f7dac)?;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x001f7db8);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x001f7db8)?;
                    c.g[S0][0] = c.g[V0][0];
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x170));
                    c.g[V0][0] = 0x1;
                    let t = c.g[V1][0] != c.g[V0][0];
                    c.g[A1][0] = c.g[S1][0];
                    if t {
                        pc = 0x001f7df0;
                        continue;
                    }
                    pc = 0x001f7dcc;
                    continue;
                }
                0x001f7dcc => {
                    c.cycles += 9;
                    c.g[RA][0] = sx(0x001f7dd4);
                    c.g[A0][0] = c.g[S5][0];
                    call_ptr(c, 0x00155130, 0x001f7dd4)?;
                    c.g[RA][0] = sx(0x001f7ddc);
                    c.g[A0][0] = c.g[V0][0];
                    call_ptr(c, 0x0020a1a8, 0x001f7ddc)?;
                    c.g[A1][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x001f7de8);
                    c.g[A0][0] = c.g[S4][0];
                    call_ptr(c, 0x00417828, 0x001f7de8)?;
                    let t = true;
                    c.g[A0][0] = c.g[S0][0];
                    if t {
                        pc = 0x001f7e0c;
                        continue;
                    }
                    pc = 0x001f7df0;
                    continue;
                }
                0x001f7df0 => {
                    c.cycles += 7;
                    c.g[RA][0] = sx(0x001f7df8);
                    c.g[A0][0] = c.g[S5][0];
                    call_ptr(c, 0x00155130, 0x001f7df8)?;
                    c.g[A2][0] = c.g[V0][0];
                    c.g[A0][0] = c.g[S4][0];
                    c.g[RA][0] = sx(0x001f7e08);
                    c.g[A1][0] = sx((c.g[S6][0] as u32).wrapping_add(0x2138));
                    call_ptr(c, 0x00417828, 0x001f7e08)?;
                    c.g[A0][0] = c.g[S0][0];
                    pc = 0x001f7e0c;
                    continue;
                }
                0x001f7e0c => {
                    c.cycles += 6;
                    c.g[RA][0] = sx(0x001f7e14);
                    c.g[A1][0] = c.g[S4][0];
                    call_ptr(c, 0x003a0c50, 0x001f7e14)?;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    c.g[V0][0] = ((c.g[S3][0] as i64) < 6i64) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V1][0] = 0x4a0000;
                    if t {
                        if back_edge_unwinds(c, 0x001f7d10) {
                            return Ok(());
                        }
                        pc = 0x001f7d10;
                        continue;
                    }
                    pc = 0x001f7e24;
                    continue;
                }
                0x001f7e24 => {
                    c.cycles += 17;
                    c.g[RA][0] = sx(0x001f7e2c);
                    call_ptr(c, 0x0028b180, 0x001f7e2c)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x001f7e38);
                    c.g[A1][0] = 0xe;
                    call_ptr(c, 0x00294f78, 0x001f7e38)?;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x210));
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x200));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x1f0));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x1e0));
                    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x1d0));
                    c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x1c0));
                    c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x1b0));
                    c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x1a0));
                    c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x190));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x180));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x220));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x001f7958, 0x001f7e68);
                    return Ok(());
                }
            }
        }
    });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::GAME_GP;

    use ssx3_ee as ee;

    /// Runs a generated function to completion as a setup step.
    pub(crate) fn run(c: &mut Cpu, addr: u32, f: fn(&mut Cpu), args: &[u64]) -> u64 {
        for (i, a) in args.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1][i]][0] = *a;
        }
        c.g[RA][0] = crate::difftest::RA as u64;
        c.pc = addr;
        f(c);
        assert_eq!(
            c.pc,
            crate::difftest::RA,
            "setup call {addr:#x} did not return"
        );
        c.g[V0][0]
    }

    // ---------------------------------------------------------- misc FE widgets

    pub(crate) use crate::game::fe::ovtemplatepausemenu::tests::oc982_machine;
    pub(crate) use crate::game::fe::ovtemplatepausemenu::tests::oc982_path_count;
    pub(crate) use crate::game::fe::ovtemplatepausemenu::tests::oc982_world;

    pub(crate) use crate::game::fe::ovtemplatepausemenu::tests::OC982_SELF;

    /// The game state bytes at `0x535bc8`: `+0x48` mode, `+0x49` flag, `+0x4a` event.
    pub(crate) const OC982_STATE: u32 = 0x0053_5bc8;

    // -- 0x001f7958 OVScreenTopTimes_Init ------------------------------------

    pub(crate) fn top_times_setup(c: &mut Cpu, seed: u32) {
        let mut r = oc982_machine(c, seed, 0x1f7958, 70);
        oc982_world(c, &mut r);
        // Event type (5, the peak events 6..11, others) and mode (0..7).
        let ev = [5u8, 6, 9, 11, 0, 3, 12, 7][seed as usize % 8];
        let mode = ((seed / 3) % 8) as u8;
        c.bus.write8(OC982_STATE + 0x4a, ev);
        c.bus.write8(OC982_STATE + 0x48, mode);
        c.bus.write32(GAME_GP.wrapping_sub(0x9f0), (seed / 5) % 2);
        c.g[A0][0] = OC982_SELF as u64;
        c.pc = 0x001f_7958;
    }

    /// OVScreenTopTimes_Init with every callee faked (some seeds unwind inside
    /// a call, some results are zero), over the event types and modes.
    #[test]
    fn ov_screen_top_times_init_matches() {
        check(
            ee::s04::f_001f7958__generated,
            ov_screen_top_times_init,
            96,
            &top_times_setup,
        );
        assert!(
            oc982_path_count(ee::s04::f_001f7958__generated, 96, &top_times_setup) >= 4,
            "fixture reaches too few paths"
        );
    }
}
