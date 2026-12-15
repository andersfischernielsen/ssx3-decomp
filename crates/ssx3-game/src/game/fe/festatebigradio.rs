//! `src/fe/festatebigradio.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::r32;

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;
use crate::call::Callee;

use crate::call::Frame;
use crate::events::back_edge_unwinds;
use crate::events::deliver_event_here;
use crate::events::event_due;

use crate::guest::Addr;

use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x0019_2d80,
        cfe_state_bragging_rights_init,
        "cFEStateBraggingRights_Init",
    ),
    (
        0x0019_41b0,
        bragging_rights_v31,
        "cFEStateBraggingRights_v31",
    ),
];

// ---------------------------------------------------------------------------
// Direct-call targets (the generated body's `c.pc = addr; Name(c)` calls).

pub(crate) mod callee {
    use super::ee;
    use super::Callee;

    /// `cFEStateBraggingRights_SetRowsVisible` (0x192740).
    pub(crate) const SET_ROWS_VISIBLE: Callee = Callee {
        addr: 0x0019_2740,
        f: ee::s02::f_00192740,
    };

    /// `cFEStateBraggingRights_SetRowMask` (0x192968).
    pub(crate) const SET_ROW_MASK: Callee = Callee {
        addr: 0x0019_2968,
        f: ee::s02::f_00192968,
    };

    /// `cFEStateBraggingRights_HideUnusedRows` (0x192970).
    pub(crate) const HIDE_UNUSED_ROWS: Callee = Callee {
        addr: 0x0019_2970,
        f: ee::s02::f_00192970,
    };

    /// `cFEStateBraggingRights_GetRowDefault` (0x193f38).
    pub(crate) const GET_ROW_DEFAULT: Callee = Callee {
        addr: 0x0019_3f38,
        f: ee::s02::f_00193f38,
    };
}

// ---------------------------------------------------------------------------
// UI object alpha.

// ---------------------------------------------------------------------------
// FE state: bragging rights.

// ---------------------------------------------------------------------------
// Bragging rights screen.

/// `void cFEStateBraggingRights_Init(cFEStateBraggingRights* self)` (0x192d80).
///
/// Opens the "bragging rights" screen (`self+0x40`), hides the two player
/// menus when the attribute bit 4 is set, picks the row table (`self+0x738`)
/// and the row count of the current game event (jump table 0x45fd20, six
/// events), then for every row sets its label text and fills the two list
/// boxes (No/Yes, Off/5s..20s or Off/3000..15000 entries) with the current
/// back-end value as selection. Finally shows or hides the net-play widgets
/// by the net flag at `gp - 0x1680`.
pub fn cfe_state_bragging_rights_init(c: &mut Cpu) {
    if c.pc != 0x0019_2d80 {
        return cfe_state_bragging_rights_init_resume(c);
    }
    guest(c, |c| 'l_192d80: loop {
        'b_192dec: {
            c.cycles += 23;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xc0));
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0xa0));
            c.g[S1][0] = c.g[A0][0];
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x90));
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x80));
            c.g[A0][0] = 0x460000;
            c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x70));
            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x338));
            c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x60));
            c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x50));
            c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x40));
            c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x30));
            c.sd((c.g[SP][0] as u32).wrapping_add(0x20), c.g[RA][0]);
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0xb0));
            c.g[S0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x10));
            call_ptr(c, 0x00317670, 0x00192dc0)?;
            c.g[A0][0] = c.g[S0][0];
            c.g[A2][0] = c.g[V0][0];
            c.g[A1][0] = c.g[S1][0];
            c.g[A3][0] = 0u64;
            call_ptr(c, 0x00397cc0, 0x00192dd4)?;
            let t = c.g[V0][0] == 0u64;
            c.sw((c.g[S1][0] as u32).wrapping_add(0x40), c.g[V0][0]);
            if t {
                break 'b_192dec;
            } else {
                c.cycles += 4;
                c.g[A0][0] = c.g[V0][0];
                c.g[A1][0] = 0u64;
                c.g[A2][0] = 0u64;
                call_ptr(c, 0x0039c870, 0x00192dec)?;
                break 'b_192dec;
            }
        }
        'b_192e1c: {
            c.cycles += 6;
            c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x1c));
            c.g[S3][0] = sx((c.g[S1][0] as u32).wrapping_add(0x6d0));
            c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 4) as u32);
            c.g[V0][0] = c.g[V0][0] & 0x1;
            let t = c.g[V0][0] == 0u64;
            c.g[S4][0] = sx((c.g[S1][0] as u32).wrapping_add(0x704));
            if t {
                break 'b_192e1c;
            } else {
                c.cycles += 6;
                c.g[A0][0] = c.g[S3][0];
                c.g[A1][0] = 0u64;
                callee::SET_ROWS_VISIBLE.call(c, 0x00192e10)?;
                c.g[A0][0] = c.g[S4][0];
                c.g[A1][0] = 0u64;
                callee::SET_ROWS_VISIBLE.call(c, 0x00192e1c)?;
                break 'b_192e1c;
            }
        }
        'b_192ea8: {
            c.cycles += 10;
            c.g[S5][0] = 0u64;
            call_ptr(c, 0x0014dc80, 0x00192e24)?;
            c.g[A0][0] = c.g[V0][0];
            c.g[A1][0] = 0u64;
            call_ptr(c, 0x0014dd58, 0x00192e30)?;
            c.g[V0][0] = 0x530000;
            c.g[A0][0] = c.lb((c.g[V0][0] as u32).wrapping_add(0x5c12));
            c.g[V1][0] = (c.g[A0][0] < 0x6u64) as u64;
            let t = c.g[V1][0] == 0u64;
            c.g[S0][0] = 0u64;
            if t {
                break 'b_192ea8;
            } else {
                'b_192ea4: {
                    'b_192e9c: {
                        'b_192e90: {
                            'b_192e84: {
                                'b_192e78: {
                                    'b_192e6c: {
                                        c.cycles += 7;
                                        c.g[V0][0] = 0x460000;
                                        c.g[V1][0] = sx((c.g[A0][0] as u32) << 2);
                                        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x2e0));
                                        c.g[V1][0] =
                                            sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                        c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                                        let t = c.g[A0][0] as u32;
                                        match t {
                                            0x00192d80 => {
                                                if event_due(c) {
                                                    deliver_event_here(c, 0x00192d80);
                                                }
                                                continue 'l_192d80;
                                            }
                                            0x00192e60 => {
                                                c.cycles += 3;
                                                c.g[V0][0] =
                                                    sx((c.g[GP][0] as u32).wrapping_sub(0x19e0));
                                                let t = true;
                                                c.g[S5][0] = 0x6;
                                                if t {
                                                    break 'b_192ea4;
                                                } else {
                                                    break 'b_192e6c;
                                                }
                                            }
                                            0x00192e6c => {
                                                break 'b_192e6c;
                                            }
                                            0x00192e78 => {
                                                break 'b_192e78;
                                            }
                                            0x00192e84 => {
                                                break 'b_192e84;
                                            }
                                            0x00192e90 => {
                                                break 'b_192e90;
                                            }
                                            0x00192e9c => {
                                                break 'b_192e9c;
                                            }
                                            _ => {
                                                c.jump_out(t, 0x00192d80, 0x0019330c);
                                                return Ok(());
                                            }
                                        }
                                    }
                                    c.cycles += 3;
                                    c.g[V0][0] = sx((c.g[GP][0] as u32).wrapping_sub(0x19d8));
                                    let t = true;
                                    c.g[S5][0] = 0x7;
                                    if t {
                                        break 'b_192ea4;
                                    } else {
                                        break 'b_192e78;
                                    }
                                }
                                c.cycles += 3;
                                c.g[V0][0] = sx((c.g[GP][0] as u32).wrapping_sub(0x19d0));
                                let t = true;
                                c.g[S5][0] = 0x7;
                                if t {
                                    break 'b_192ea4;
                                } else {
                                    break 'b_192e84;
                                }
                            }
                            c.cycles += 3;
                            c.g[V0][0] = sx((c.g[GP][0] as u32).wrapping_sub(0x19c8));
                            let t = true;
                            c.g[S5][0] = 0x7;
                            if t {
                                break 'b_192ea4;
                            } else {
                                break 'b_192e90;
                            }
                        }
                        c.cycles += 3;
                        c.g[V0][0] = sx((c.g[GP][0] as u32).wrapping_sub(0x19c0));
                        let t = true;
                        c.g[S5][0] = 0x5;
                        if t {
                            break 'b_192ea4;
                        } else {
                            break 'b_192e9c;
                        }
                    }
                    c.cycles += 2;
                    c.g[V0][0] = sx((c.g[GP][0] as u32).wrapping_sub(0x19b8));
                    c.g[S5][0] = 0x7;
                    break 'b_192ea4;
                }
                c.cycles += 1;
                c.sw((c.g[S1][0] as u32).wrapping_add(0x738), c.g[V0][0]);
                break 'b_192ea8;
            }
        }
        'b_192ed4: {
            c.cycles += 2;
            let t = c.g[S5][0] == 0u64;
            c.g[A0][0] = 0u64;
            if t {
                break 'b_192ed4;
            } else {
                c.cycles += 2;
                c.g[A1][0] = 0x1;
                'l_192eb8: loop {
                    c.cycles += 7;
                    c.g[V1][0] = sx((c.g[A1][0] as u32) << ((c.g[A0][0] as u32) & 31));
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                    c.g[V0][0] = ((c.g[A0][0] as i64) < (c.g[S5][0] as i64)) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[S0][0] = c.g[S0][0] | c.g[V1][0];
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x00192eb8);
                        }
                        continue 'l_192eb8;
                    } else {
                        break 'b_192ed4;
                    }
                }
            }
        }
        'b_193190: {
            c.cycles += 21;
            c.g[A0][0] = c.g[S3][0];
            c.g[A1][0] = c.g[S0][0];
            callee::SET_ROW_MASK.call(c, 0x00192ee0)?;
            c.g[S2][0] = 0u64;
            c.g[A1][0] = c.g[S0][0];
            c.g[A0][0] = c.g[S4][0];
            callee::SET_ROW_MASK.call(c, 0x00192ef0)?;
            c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
            c.g[A0][0] = c.g[S3][0];
            callee::HIDE_UNUSED_ROWS.call(c, 0x00192efc)?;
            c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
            c.g[A0][0] = c.g[S4][0];
            callee::HIDE_UNUSED_ROWS.call(c, 0x00192f08)?;
            c.g[V0][0] = 0x4a0000;
            c.g[A2][0] = sx((c.g[V0][0] as u32).wrapping_add(0x14f8));
            c.g[V1][0] = c.lb(c.g[A2][0] as u32);
            c.g[A0][0] = c.lb((c.g[A2][0] as u32).wrapping_add(0x1));
            c.sb(c.g[SP][0] as u32, c.g[V1][0]);
            c.sb((c.g[SP][0] as u32).wrapping_add(0x1), c.g[A0][0]);
            let t = c.g[S5][0] == 0u64;
            c.g[A0][0] = 0x4a0000;
            if t {
                break 'b_193190;
            } else {
                c.cycles += 2;
                c.g[V0][0] = sx((c.g[S2][0] as u32).wrapping_add(0x31));
                'l_192f30: loop {
                    'b_192f88: {
                        c.cycles += 9;
                        c.g[A0][0] = c.g[SP][0];
                        c.sb(c.g[SP][0] as u32, c.g[V0][0]);
                        call_ptr(c, 0x00317670, 0x00192f3c)?;
                        c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
                        c.g[A1][0] = c.g[V0][0];
                        call_ptr(c, 0x0039d860, 0x00192f48)?;
                        c.g[S0][0] = c.g[V0][0];
                        let t = c.g[S0][0] == 0u64;
                        c.g[S3][0] = 0u64;
                        if t {
                            break 'b_192f88;
                        } else {
                            c.cycles += 13;
                            c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x738));
                            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S2][0] as u32));
                            c.g[V1][0] = c.lb(c.g[V0][0] as u32);
                            c.g[V0][0] = 0x440000;
                            c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1108));
                            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                            c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                            call_ptr(c, 0x00317670, 0x00192f78)?;
                            c.g[A0][0] = c.g[S0][0];
                            c.g[A1][0] = c.g[V0][0];
                            call_ptr(c, 0x003a1000, 0x00192f84)?;
                            c.g[S3][0] = 0u64;
                            break 'b_192f88;
                        }
                    }
                    c.cycles += 6;
                    c.g[S6][0] = sx((c.g[S2][0] as u32) << 2);
                    c.g[S7][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                    c.g[S4][0] = 0x460000;
                    c.g[FP][0] = 0x4a0000;
                    c.g[V0][0] = 0x34;
                    'l_192fa0: loop {
                        'b_193170: {
                            'b_1930d4: {
                                'b_19309c: {
                                    'b_193030: {
                                        'b_192ff4: {
                                            'b_192fe0: {
                                                c.cycles += 10;
                                                c.g[V1][0] =
                                                    c.lw((c.g[S1][0] as u32).wrapping_add(0x738));
                                                c.mult(0, 4, 19, 2);
                                                c.sb((c.g[SP][0] as u32).wrapping_add(0x10), 0u64);
                                                c.g[V1][0] = sx((c.g[V1][0] as u32)
                                                    .wrapping_add(c.g[S2][0] as u32));
                                                c.g[A1][0] = c.lb(c.g[V1][0] as u32);
                                                c.g[V0][0] = sx((c.g[A0][0] as u32)
                                                    .wrapping_add(c.g[S1][0] as u32));
                                                c.g[V1][0] = ((c.g[A1][0] as i64) < 7i64) as u64;
                                                c.g[V0][0] = sx((c.g[V0][0] as u32)
                                                    .wrapping_add(c.g[S6][0] as u32));
                                                let t = c.g[V1][0] == 0u64;
                                                c.g[S0][0] =
                                                    c.lw((c.g[V0][0] as u32).wrapping_add(0x6d8));
                                                if t {
                                                    break 'b_192fe0;
                                                } else {
                                                    c.cycles += 2;
                                                    if (c.g[A1][0] as i64) > 0 {
                                                        c.g[A0][0] = 0x460000;
                                                        break 'b_192ff4;
                                                    } else {
                                                        c.cycles += 2;
                                                        let t = c.g[A1][0] == 0u64;

                                                        if t {
                                                            break 'b_193030;
                                                        } else {
                                                            c.cycles += 2;
                                                            let t = true;
                                                            c.g[S3][0] = sx((c.g[S3][0] as u32)
                                                                .wrapping_add(0x1));
                                                            if t {
                                                                break 'b_193170;
                                                            } else {
                                                                break 'b_192fe0;
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                            c.cycles += 3;
                                            c.g[V0][0] = 0x7;
                                            let t = c.g[A1][0] == c.g[V0][0];

                                            if t {
                                                break 'b_1930d4;
                                            } else {
                                                c.cycles += 2;
                                                let t = true;
                                                c.g[S3][0] =
                                                    sx((c.g[S3][0] as u32).wrapping_add(0x1));
                                                if t {
                                                    break 'b_193170;
                                                } else {
                                                    break 'b_192ff4;
                                                }
                                            }
                                        }
                                        c.cycles += 15;
                                        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x328));
                                        call_ptr(c, 0x00317670, 0x00192ffc)?;
                                        c.g[A1][0] = c.g[V0][0];
                                        c.g[A2][0] = 0u64;
                                        c.g[A0][0] = c.g[S0][0];
                                        call_ptr(c, 0x0039a568, 0x0019300c)?;
                                        c.g[A0][0] = 0x460000;
                                        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x2338));
                                        call_ptr(c, 0x00317670, 0x00193018)?;
                                        c.g[A1][0] = c.g[V0][0];
                                        c.g[A0][0] = c.g[S0][0];
                                        c.g[A2][0] = 0x1;
                                        call_ptr(c, 0x0039a568, 0x00193028)?;
                                        let t = true;
                                        c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x738));
                                        if t {
                                            break 'b_19309c;
                                        } else {
                                            break 'b_193030;
                                        }
                                    }
                                    c.cycles += 27;
                                    c.g[A0][0] = sx((c.g[S4][0] as u32).wrapping_sub(0x20c0));
                                    call_ptr(c, 0x00317670, 0x00193038)?;
                                    c.g[A2][0] = 0u64;
                                    c.g[A1][0] = c.g[V0][0];
                                    c.g[A0][0] = c.g[S0][0];
                                    call_ptr(c, 0x0039a568, 0x00193048)?;
                                    c.g[A2][0] = 0x4a0000;
                                    c.g[A0][0] = c.g[S0][0];
                                    c.g[A1][0] = sx((c.g[A2][0] as u32).wrapping_add(0x16e0));
                                    c.g[A2][0] = 0x5;
                                    call_ptr(c, 0x0039a3f8, 0x0019305c)?;
                                    c.g[V0][0] = 0x4a0000;
                                    c.g[A0][0] = c.g[S0][0];
                                    c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x16d8));
                                    c.g[A2][0] = 0xa;
                                    call_ptr(c, 0x0039a3f8, 0x00193070)?;
                                    c.g[V1][0] = 0x4a0000;
                                    c.g[A2][0] = 0xf;
                                    c.g[A1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1758));
                                    c.g[A0][0] = c.g[S0][0];
                                    call_ptr(c, 0x0039a3f8, 0x00193084)?;
                                    c.g[A2][0] = 0x4a0000;
                                    c.g[A0][0] = c.g[S0][0];
                                    c.g[A1][0] = sx((c.g[A2][0] as u32).wrapping_add(0x1760));
                                    c.g[A2][0] = 0x14;
                                    call_ptr(c, 0x0039a3f8, 0x00193098)?;
                                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x738));
                                    break 'b_19309c;
                                }
                                c.cycles += 14;
                                c.g[A0][0] = c.g[S1][0];
                                c.g[A1][0] = c.g[S3][0];
                                c.g[V1][0] =
                                    sx((c.g[V1][0] as u32).wrapping_add(c.g[S2][0] as u32));
                                c.g[A2][0] = c.lb(c.g[V1][0] as u32);
                                callee::GET_ROW_DEFAULT.call(c, 0x001930b0)?;
                                c.g[A1][0] = c.g[V0][0];
                                c.g[A0][0] = c.g[S0][0];
                                c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                                call_ptr(c, 0x0039a768, 0x001930c0)?;
                                c.g[A1][0] = c.lbu((c.g[SP][0] as u32).wrapping_add(0x10));
                                c.g[A0][0] = c.g[S0][0];
                                call_ptr(c, 0x0039a7a8, 0x001930cc)?;
                                let t = true;
                                c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                                if t {
                                    break 'b_193170;
                                } else {
                                    break 'b_1930d4;
                                }
                            }
                            c.cycles += 39;
                            c.g[A0][0] = sx((c.g[S4][0] as u32).wrapping_sub(0x20c0));
                            call_ptr(c, 0x00317670, 0x001930dc)?;
                            c.g[A1][0] = c.g[V0][0];
                            c.g[A0][0] = c.g[S0][0];
                            c.g[A2][0] = 0u64;
                            call_ptr(c, 0x0039a568, 0x001930ec)?;
                            c.g[A0][0] = c.g[S0][0];
                            c.g[A1][0] = sx((c.g[FP][0] as u32).wrapping_add(0x1768));
                            c.g[A2][0] = 0xbb8;
                            call_ptr(c, 0x0039a3f8, 0x001930fc)?;
                            c.g[V0][0] = 0x4a0000;
                            c.g[A0][0] = c.g[S0][0];
                            c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1770));
                            c.g[A2][0] = 0x1388;
                            call_ptr(c, 0x0039a3f8, 0x00193110)?;
                            c.g[V1][0] = 0x4a0000;
                            c.g[A0][0] = c.g[S0][0];
                            c.g[A1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1778));
                            c.g[A2][0] = 0x2710;
                            call_ptr(c, 0x0039a3f8, 0x00193124)?;
                            c.g[A1][0] = 0x4a0000;
                            c.g[A0][0] = c.g[S0][0];
                            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1780));
                            c.g[A2][0] = 0x3a98;
                            call_ptr(c, 0x0039a3f8, 0x00193138)?;
                            c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x738));
                            c.g[A0][0] = c.g[S1][0];
                            c.g[A1][0] = c.g[S3][0];
                            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[S2][0] as u32));
                            c.g[A2][0] = c.lb(c.g[V1][0] as u32);
                            callee::GET_ROW_DEFAULT.call(c, 0x00193150)?;
                            c.g[A1][0] = c.g[V0][0];
                            c.g[A0][0] = c.g[S0][0];
                            c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                            call_ptr(c, 0x0039a768, 0x00193160)?;
                            c.g[A1][0] = c.lbu((c.g[SP][0] as u32).wrapping_add(0x10));
                            c.g[A0][0] = c.g[S0][0];
                            call_ptr(c, 0x0039a7a8, 0x0019316c)?;
                            c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                            break 'b_193170;
                        }
                        c.cycles += 3;
                        c.g[V0][0] = ((c.g[S3][0] as i64) < 2i64) as u64;
                        let t = c.g[V0][0] != 0u64;
                        c.g[V0][0] = 0x34;
                        if t {
                            if event_due(c) {
                                deliver_event_here(c, 0x00192fa0);
                            }
                            continue 'l_192fa0;
                        } else {
                            c.cycles += 4;
                            c.g[S2][0] = c.g[S7][0];
                            c.g[V0][0] = ((c.g[S2][0] as i64) < (c.g[S5][0] as i64)) as u64;
                            let t = c.g[V0][0] != 0u64;
                            c.g[V0][0] = sx((c.g[S2][0] as u32).wrapping_add(0x31));
                            if t {
                                if event_due(c) {
                                    deliver_event_here(c, 0x00192f30);
                                }
                                continue 'l_192f30;
                            } else {
                                c.cycles += 1;
                                c.g[A0][0] = 0x4a0000;
                                break 'b_193190;
                            }
                        }
                    }
                }
            }
        }
        'b_193260: {
            'b_19325c: {
                c.cycles += 8;
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1580));
                call_ptr(c, 0x00317670, 0x00193198)?;
                c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
                c.g[A1][0] = c.g[V0][0];
                call_ptr(c, 0x0039d860, 0x001931a4)?;
                c.g[A2][0] = c.g[V0][0];
                let t = c.g[A2][0] == 0u64;
                c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x1680));
                if t {
                    break 'b_19325c;
                } else {
                    'b_193248: {
                        c.cycles += 3;
                        c.g[V0][0] = c.g[V0][0] ^ 0x1;
                        let t = c.g[V0][0] != 0u64;
                        c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                        if t {
                            break 'b_193248;
                        } else {
                            'b_193208: {
                                c.cycles += 14;
                                c.g[A1][0] = 0x1;
                                c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                                let t = c.g[V1][0] as u32;
                                c.g[A0][0] =
                                    sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                call_ptr(c, t, 0x001931d0)?;
                                c.g[A0][0] = 0x460000;
                                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x318));
                                call_ptr(c, 0x00317670, 0x001931dc)?;
                                c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
                                c.g[A1][0] = c.g[V0][0];
                                call_ptr(c, 0x0039d860, 0x001931e8)?;
                                c.g[A2][0] = c.g[V0][0];
                                let t = c.g[A2][0] == 0u64;
                                c.g[A1][0] = 0u64;
                                if t {
                                    break 'b_193208;
                                } else {
                                    c.cycles += 5;
                                    c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                                    let t = c.g[V1][0] as u32;
                                    c.g[A0][0] =
                                        sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                    call_ptr(c, t, 0x00193208)?;
                                    break 'b_193208;
                                }
                            }
                            c.cycles += 9;
                            c.g[A0][0] = 0x460000;
                            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x308));
                            call_ptr(c, 0x00317670, 0x00193214)?;
                            c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
                            c.g[A1][0] = c.g[V0][0];
                            call_ptr(c, 0x0039d860, 0x00193220)?;
                            c.g[A2][0] = c.g[V0][0];
                            let t = c.g[A2][0] == 0u64;
                            c.g[A1][0] = 0u64;
                            if t {
                                break 'b_19325c;
                            } else {
                                c.cycles += 7;
                                c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                                c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                                let t = c.g[V1][0] as u32;
                                c.g[A0][0] =
                                    sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                call_ptr(c, t, 0x00193240)?;
                                let t = true;
                                c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x1680));
                                if t {
                                    break 'b_193260;
                                } else {
                                    break 'b_193248;
                                }
                            }
                        }
                    }
                    c.cycles += 5;
                    c.g[A1][0] = 0u64;
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                    let t = c.g[V1][0] as u32;
                    c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x0019325c)?;
                    break 'b_19325c;
                }
            }
            c.cycles += 1;
            c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x1680));
            break 'b_193260;
        }
        'b_1932e0: {
            c.cycles += 3;
            c.g[V0][0] = c.g[V0][0] ^ 0x1;
            let t = c.g[V0][0] != 0u64;
            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xb0));
            if t {
                break 'b_1932e0;
            } else {
                'b_1932a4: {
                    c.cycles += 9;
                    c.g[A0][0] = 0x4a0000;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1588));
                    call_ptr(c, 0x00317670, 0x00193278)?;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x00193284)?;
                    c.g[A2][0] = c.g[V0][0];
                    let t = c.g[A2][0] == 0u64;
                    c.g[A1][0] = 0u64;
                    if t {
                        break 'b_1932a4;
                    } else {
                        c.cycles += 5;
                        c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                        c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                        let t = c.g[V1][0] as u32;
                        c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                        call_ptr(c, t, 0x001932a4)?;
                        break 'b_1932a4;
                    }
                }
                'b_1932dc: {
                    c.cycles += 9;
                    c.g[A0][0] = 0x460000;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x2f8));
                    call_ptr(c, 0x00317670, 0x001932b0)?;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x001932bc)?;
                    c.g[A2][0] = c.g[V0][0];
                    let t = c.g[A2][0] == 0u64;
                    c.g[A1][0] = 0u64;
                    if t {
                        break 'b_1932dc;
                    } else {
                        c.cycles += 5;
                        c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                        c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                        let t = c.g[V1][0] as u32;
                        c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                        call_ptr(c, t, 0x001932dc)?;
                        break 'b_1932dc;
                    }
                }
                c.cycles += 1;
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xb0));
                break 'b_1932e0;
            }
        }
        c.cycles += 11;
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0xa0));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x90));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x20));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xc0));
        c.pc = t;
        return Ok(());
    });
}

/// Native resume of `cfe_state_bragging_rights_init` (converted from the `entries` body): any entry
/// other than 0x00192d80, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn cfe_state_bragging_rights_init_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x00192d80 => {
                    c.cycles += 23;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xc0));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0xa0));
                    c.g[S1][0] = c.g[A0][0];
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x90));
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.g[A0][0] = 0x460000;
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x338));
                    c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x20), c.g[RA][0]);
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0xb0));
                    c.g[RA][0] = sx(0x00192dc0);
                    c.g[S0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x10));
                    call_ptr(c, 0x00317670, 0x00192dc0)?;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A2][0] = c.g[V0][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x00192dd4);
                    c.g[A3][0] = 0u64;
                    call_ptr(c, 0x00397cc0, 0x00192dd4)?;
                    let t = c.g[V0][0] == 0u64;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x40), c.g[V0][0]);
                    if t {
                        pc = 0x00192dec;
                        continue;
                    }
                    pc = 0x00192ddc;
                    continue;
                }
                0x00192ddc => {
                    c.cycles += 4;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[A1][0] = 0u64;
                    c.g[RA][0] = sx(0x00192dec);
                    c.g[A2][0] = 0u64;
                    call_ptr(c, 0x0039c870, 0x00192dec)?;
                    pc = 0x00192dec;
                    continue;
                }
                0x00192dec => {
                    c.cycles += 6;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x1c));
                    c.g[S3][0] = sx((c.g[S1][0] as u32).wrapping_add(0x6d0));
                    c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 4) as u32);
                    c.g[V0][0] = c.g[V0][0] & 0x1;
                    let t = c.g[V0][0] == 0u64;
                    c.g[S4][0] = sx((c.g[S1][0] as u32).wrapping_add(0x704));
                    if t {
                        pc = 0x00192e1c;
                        continue;
                    }
                    pc = 0x00192e04;
                    continue;
                }
                0x00192e04 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[RA][0] = sx(0x00192e10);
                    c.g[A1][0] = 0u64;
                    Callee {
                        addr: 0x00192740,
                        f: ee::s02::cFEStateBraggingRights_SetRowsVisible,
                    }
                    .call(c, 0x00192e10)?;
                    c.g[A0][0] = c.g[S4][0];
                    c.g[RA][0] = sx(0x00192e1c);
                    c.g[A1][0] = 0u64;
                    Callee {
                        addr: 0x00192740,
                        f: ee::s02::cFEStateBraggingRights_SetRowsVisible,
                    }
                    .call(c, 0x00192e1c)?;
                    pc = 0x00192e1c;
                    continue;
                }
                0x00192e1c => {
                    c.cycles += 10;
                    c.g[RA][0] = sx(0x00192e24);
                    c.g[S5][0] = 0u64;
                    call_ptr(c, 0x0014dc80, 0x00192e24)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x00192e30);
                    c.g[A1][0] = 0u64;
                    call_ptr(c, 0x0014dd58, 0x00192e30)?;
                    c.g[V0][0] = 0x530000;
                    c.g[A0][0] = c.lb((c.g[V0][0] as u32).wrapping_add(0x5c12));
                    c.g[V1][0] = (c.g[A0][0] < 0x6u64) as u64;
                    let t = c.g[V1][0] == 0u64;
                    c.g[S0][0] = 0u64;
                    if t {
                        pc = 0x00192ea8;
                        continue;
                    }
                    pc = 0x00192e44;
                    continue;
                }
                0x00192e44 => {
                    c.cycles += 7;
                    c.g[V0][0] = 0x460000;
                    c.g[V1][0] = sx((c.g[A0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x2e0));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[A0][0] as u32;

                    pc = t;
                    continue;
                }
                0x00192e60 => {
                    c.cycles += 3;
                    c.g[V0][0] = sx((c.g[GP][0] as u32).wrapping_sub(0x19e0));
                    let t = true;
                    c.g[S5][0] = 0x6;
                    if t {
                        pc = 0x00192ea4;
                        continue;
                    }
                    pc = 0x00192e6c;
                    continue;
                }
                0x00192e6c => {
                    c.cycles += 3;
                    c.g[V0][0] = sx((c.g[GP][0] as u32).wrapping_sub(0x19d8));
                    let t = true;
                    c.g[S5][0] = 0x7;
                    if t {
                        pc = 0x00192ea4;
                        continue;
                    }
                    pc = 0x00192e78;
                    continue;
                }
                0x00192e78 => {
                    c.cycles += 3;
                    c.g[V0][0] = sx((c.g[GP][0] as u32).wrapping_sub(0x19d0));
                    let t = true;
                    c.g[S5][0] = 0x7;
                    if t {
                        pc = 0x00192ea4;
                        continue;
                    }
                    pc = 0x00192e84;
                    continue;
                }
                0x00192e84 => {
                    c.cycles += 3;
                    c.g[V0][0] = sx((c.g[GP][0] as u32).wrapping_sub(0x19c8));
                    let t = true;
                    c.g[S5][0] = 0x7;
                    if t {
                        pc = 0x00192ea4;
                        continue;
                    }
                    pc = 0x00192e90;
                    continue;
                }
                0x00192e90 => {
                    c.cycles += 3;
                    c.g[V0][0] = sx((c.g[GP][0] as u32).wrapping_sub(0x19c0));
                    let t = true;
                    c.g[S5][0] = 0x5;
                    if t {
                        pc = 0x00192ea4;
                        continue;
                    }
                    pc = 0x00192e9c;
                    continue;
                }
                0x00192e9c => {
                    c.cycles += 2;
                    c.g[V0][0] = sx((c.g[GP][0] as u32).wrapping_sub(0x19b8));
                    c.g[S5][0] = 0x7;
                    pc = 0x00192ea4;
                    continue;
                }
                0x00192ea4 => {
                    c.cycles += 1;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x738), c.g[V0][0]);
                    pc = 0x00192ea8;
                    continue;
                }
                0x00192ea8 => {
                    c.cycles += 2;
                    let t = c.g[S5][0] == 0u64;
                    c.g[A0][0] = 0u64;
                    if t {
                        pc = 0x00192ed4;
                        continue;
                    }
                    pc = 0x00192eb0;
                    continue;
                }
                0x00192eb0 => {
                    c.cycles += 2;
                    c.g[A1][0] = 0x1;
                    pc = 0x00192eb8;
                    continue;
                }
                0x00192eb8 => {
                    c.cycles += 7;
                    c.g[V1][0] = sx((c.g[A1][0] as u32) << ((c.g[A0][0] as u32) & 31));
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                    c.g[V0][0] = ((c.g[A0][0] as i64) < (c.g[S5][0] as i64)) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[S0][0] = c.g[S0][0] | c.g[V1][0];
                    if t {
                        if back_edge_unwinds(c, 0x00192eb8) {
                            return Ok(());
                        }
                        pc = 0x00192eb8;
                        continue;
                    }
                    pc = 0x00192ed4;
                    continue;
                }
                0x00192ed4 => {
                    c.cycles += 21;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[RA][0] = sx(0x00192ee0);
                    c.g[A1][0] = c.g[S0][0];
                    Callee {
                        addr: 0x00192968,
                        f: ee::s02::cFEStateBraggingRights_SetRowMask,
                    }
                    .call(c, 0x00192ee0)?;
                    c.g[S2][0] = 0u64;
                    c.g[A1][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x00192ef0);
                    c.g[A0][0] = c.g[S4][0];
                    Callee {
                        addr: 0x00192968,
                        f: ee::s02::cFEStateBraggingRights_SetRowMask,
                    }
                    .call(c, 0x00192ef0)?;
                    c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x00192efc);
                    c.g[A0][0] = c.g[S3][0];
                    Callee {
                        addr: 0x00192970,
                        f: ee::s02::cFEStateBraggingRights_HideUnusedRows,
                    }
                    .call(c, 0x00192efc)?;
                    c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x00192f08);
                    c.g[A0][0] = c.g[S4][0];
                    Callee {
                        addr: 0x00192970,
                        f: ee::s02::cFEStateBraggingRights_HideUnusedRows,
                    }
                    .call(c, 0x00192f08)?;
                    c.g[V0][0] = 0x4a0000;
                    c.g[A2][0] = sx((c.g[V0][0] as u32).wrapping_add(0x14f8));
                    c.g[V1][0] = c.lb(c.g[A2][0] as u32);
                    c.g[A0][0] = c.lb((c.g[A2][0] as u32).wrapping_add(0x1));
                    c.sb(c.g[SP][0] as u32, c.g[V1][0]);
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x1), c.g[A0][0]);
                    let t = c.g[S5][0] == 0u64;
                    c.g[A0][0] = 0x4a0000;
                    if t {
                        pc = 0x00193190;
                        continue;
                    }
                    pc = 0x00192f28;
                    continue;
                }
                0x00192f28 => {
                    c.cycles += 2;
                    c.g[V0][0] = sx((c.g[S2][0] as u32).wrapping_add(0x31));
                    pc = 0x00192f30;
                    continue;
                }
                0x00192f30 => {
                    c.cycles += 9;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[RA][0] = sx(0x00192f3c);
                    c.sb(c.g[SP][0] as u32, c.g[V0][0]);
                    call_ptr(c, 0x00317670, 0x00192f3c)?;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x00192f48);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x00192f48)?;
                    c.g[S0][0] = c.g[V0][0];
                    let t = c.g[S0][0] == 0u64;
                    c.g[S3][0] = 0u64;
                    if t {
                        pc = 0x00192f88;
                        continue;
                    }
                    pc = 0x00192f54;
                    continue;
                }
                0x00192f54 => {
                    c.cycles += 13;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x738));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S2][0] as u32));
                    c.g[V1][0] = c.lb(c.g[V0][0] as u32);
                    c.g[V0][0] = 0x440000;
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1108));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[RA][0] = sx(0x00192f78);
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    call_ptr(c, 0x00317670, 0x00192f78)?;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x00192f84);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x003a1000, 0x00192f84)?;
                    c.g[S3][0] = 0u64;
                    pc = 0x00192f88;
                    continue;
                }
                0x00192f88 => {
                    c.cycles += 6;
                    c.g[S6][0] = sx((c.g[S2][0] as u32) << 2);
                    c.g[S7][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                    c.g[S4][0] = 0x460000;
                    c.g[FP][0] = 0x4a0000;
                    c.g[V0][0] = 0x34;
                    pc = 0x00192fa0;
                    continue;
                }
                0x00192fa0 => {
                    c.cycles += 10;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x738));
                    c.mult(0, 4, 19, 2);
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x10), 0u64);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[S2][0] as u32));
                    c.g[A1][0] = c.lb(c.g[V1][0] as u32);
                    c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[S1][0] as u32));
                    c.g[V1][0] = ((c.g[A1][0] as i64) < 7i64) as u64;
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S6][0] as u32));
                    let t = c.g[V1][0] == 0u64;
                    c.g[S0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x6d8));
                    if t {
                        pc = 0x00192fe0;
                        continue;
                    }
                    pc = 0x00192fc8;
                    continue;
                }
                0x00192fc8 => {
                    c.cycles += 2;

                    if (c.g[A1][0] as i64) > 0 {
                        c.g[A0][0] = 0x460000;
                        pc = 0x00192ff4;
                        continue;
                    }
                    pc = 0x00192fd0;
                    continue;
                }
                0x00192fd0 => {
                    c.cycles += 2;
                    let t = c.g[A1][0] == 0u64;

                    if t {
                        pc = 0x00193030;
                        continue;
                    }
                    pc = 0x00192fd8;
                    continue;
                }
                0x00192fd8 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    if t {
                        pc = 0x00193170;
                        continue;
                    }
                    pc = 0x00192fe0;
                    continue;
                }
                0x00192fe0 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x7;
                    let t = c.g[A1][0] == c.g[V0][0];

                    if t {
                        pc = 0x001930d4;
                        continue;
                    }
                    pc = 0x00192fec;
                    continue;
                }
                0x00192fec => {
                    c.cycles += 2;
                    let t = true;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    if t {
                        pc = 0x00193170;
                        continue;
                    }
                    pc = 0x00192ff4;
                    continue;
                }
                0x00192ff4 => {
                    c.cycles += 15;
                    c.g[RA][0] = sx(0x00192ffc);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x328));
                    call_ptr(c, 0x00317670, 0x00192ffc)?;
                    c.g[A1][0] = c.g[V0][0];
                    c.g[A2][0] = 0u64;
                    c.g[RA][0] = sx(0x0019300c);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x0039a568, 0x0019300c)?;
                    c.g[A0][0] = 0x460000;
                    c.g[RA][0] = sx(0x00193018);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x2338));
                    call_ptr(c, 0x00317670, 0x00193018)?;
                    c.g[A1][0] = c.g[V0][0];
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x00193028);
                    c.g[A2][0] = 0x1;
                    call_ptr(c, 0x0039a568, 0x00193028)?;
                    let t = true;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x738));
                    if t {
                        pc = 0x0019309c;
                        continue;
                    }
                    pc = 0x00193030;
                    continue;
                }
                0x00193030 => {
                    c.cycles += 27;
                    c.g[RA][0] = sx(0x00193038);
                    c.g[A0][0] = sx((c.g[S4][0] as u32).wrapping_sub(0x20c0));
                    call_ptr(c, 0x00317670, 0x00193038)?;
                    c.g[A2][0] = 0u64;
                    c.g[A1][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x00193048);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x0039a568, 0x00193048)?;
                    c.g[A2][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = sx((c.g[A2][0] as u32).wrapping_add(0x16e0));
                    c.g[RA][0] = sx(0x0019305c);
                    c.g[A2][0] = 0x5;
                    call_ptr(c, 0x0039a3f8, 0x0019305c)?;
                    c.g[V0][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x16d8));
                    c.g[RA][0] = sx(0x00193070);
                    c.g[A2][0] = 0xa;
                    call_ptr(c, 0x0039a3f8, 0x00193070)?;
                    c.g[V1][0] = 0x4a0000;
                    c.g[A2][0] = 0xf;
                    c.g[A1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1758));
                    c.g[RA][0] = sx(0x00193084);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x0039a3f8, 0x00193084)?;
                    c.g[A2][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = sx((c.g[A2][0] as u32).wrapping_add(0x1760));
                    c.g[RA][0] = sx(0x00193098);
                    c.g[A2][0] = 0x14;
                    call_ptr(c, 0x0039a3f8, 0x00193098)?;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x738));
                    pc = 0x0019309c;
                    continue;
                }
                0x0019309c => {
                    c.cycles += 14;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[A1][0] = c.g[S3][0];
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[S2][0] as u32));
                    c.g[RA][0] = sx(0x001930b0);
                    c.g[A2][0] = c.lb(c.g[V1][0] as u32);
                    Callee {
                        addr: 0x00193f38,
                        f: ee::s02::cFEStateBraggingRights_GetRowDefault,
                    }
                    .call(c, 0x001930b0)?;
                    c.g[A1][0] = c.g[V0][0];
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x001930c0);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                    call_ptr(c, 0x0039a768, 0x001930c0)?;
                    c.g[A1][0] = c.lbu((c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[RA][0] = sx(0x001930cc);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x0039a7a8, 0x001930cc)?;
                    let t = true;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    if t {
                        pc = 0x00193170;
                        continue;
                    }
                    pc = 0x001930d4;
                    continue;
                }
                0x001930d4 => {
                    c.cycles += 39;
                    c.g[RA][0] = sx(0x001930dc);
                    c.g[A0][0] = sx((c.g[S4][0] as u32).wrapping_sub(0x20c0));
                    call_ptr(c, 0x00317670, 0x001930dc)?;
                    c.g[A1][0] = c.g[V0][0];
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x001930ec);
                    c.g[A2][0] = 0u64;
                    call_ptr(c, 0x0039a568, 0x001930ec)?;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = sx((c.g[FP][0] as u32).wrapping_add(0x1768));
                    c.g[RA][0] = sx(0x001930fc);
                    c.g[A2][0] = 0xbb8;
                    call_ptr(c, 0x0039a3f8, 0x001930fc)?;
                    c.g[V0][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1770));
                    c.g[RA][0] = sx(0x00193110);
                    c.g[A2][0] = 0x1388;
                    call_ptr(c, 0x0039a3f8, 0x00193110)?;
                    c.g[V1][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1778));
                    c.g[RA][0] = sx(0x00193124);
                    c.g[A2][0] = 0x2710;
                    call_ptr(c, 0x0039a3f8, 0x00193124)?;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1780));
                    c.g[RA][0] = sx(0x00193138);
                    c.g[A2][0] = 0x3a98;
                    call_ptr(c, 0x0039a3f8, 0x00193138)?;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x738));
                    c.g[A0][0] = c.g[S1][0];
                    c.g[A1][0] = c.g[S3][0];
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[S2][0] as u32));
                    c.g[RA][0] = sx(0x00193150);
                    c.g[A2][0] = c.lb(c.g[V1][0] as u32);
                    Callee {
                        addr: 0x00193f38,
                        f: ee::s02::cFEStateBraggingRights_GetRowDefault,
                    }
                    .call(c, 0x00193150)?;
                    c.g[A1][0] = c.g[V0][0];
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x00193160);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                    call_ptr(c, 0x0039a768, 0x00193160)?;
                    c.g[A1][0] = c.lbu((c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[RA][0] = sx(0x0019316c);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x0039a7a8, 0x0019316c)?;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    pc = 0x00193170;
                    continue;
                }
                0x00193170 => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[S3][0] as i64) < 2i64) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x34;
                    if t {
                        if back_edge_unwinds(c, 0x00192fa0) {
                            return Ok(());
                        }
                        pc = 0x00192fa0;
                        continue;
                    }
                    pc = 0x0019317c;
                    continue;
                }
                0x0019317c => {
                    c.cycles += 4;
                    c.g[S2][0] = c.g[S7][0];
                    c.g[V0][0] = ((c.g[S2][0] as i64) < (c.g[S5][0] as i64)) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = sx((c.g[S2][0] as u32).wrapping_add(0x31));
                    if t {
                        if back_edge_unwinds(c, 0x00192f30) {
                            return Ok(());
                        }
                        pc = 0x00192f30;
                        continue;
                    }
                    pc = 0x0019318c;
                    continue;
                }
                0x0019318c => {
                    c.cycles += 1;
                    c.g[A0][0] = 0x4a0000;
                    pc = 0x00193190;
                    continue;
                }
                0x00193190 => {
                    c.cycles += 8;
                    c.g[RA][0] = sx(0x00193198);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1580));
                    call_ptr(c, 0x00317670, 0x00193198)?;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x001931a4);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x001931a4)?;
                    c.g[A2][0] = c.g[V0][0];
                    let t = c.g[A2][0] == 0u64;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x1680));
                    if t {
                        pc = 0x0019325c;
                        continue;
                    }
                    pc = 0x001931b0;
                    continue;
                }
                0x001931b0 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.g[V0][0] ^ 0x1;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x00193248;
                        continue;
                    }
                    pc = 0x001931bc;
                    continue;
                }
                0x001931bc => {
                    c.cycles += 14;
                    c.g[A1][0] = 0x1;
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x001931d0);
                    c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001931d0)?;
                    c.g[A0][0] = 0x460000;
                    c.g[RA][0] = sx(0x001931dc);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x318));
                    call_ptr(c, 0x00317670, 0x001931dc)?;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x001931e8);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x001931e8)?;
                    c.g[A2][0] = c.g[V0][0];
                    let t = c.g[A2][0] == 0u64;
                    c.g[A1][0] = 0u64;
                    if t {
                        pc = 0x00193208;
                        continue;
                    }
                    pc = 0x001931f4;
                    continue;
                }
                0x001931f4 => {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x00193208);
                    c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x00193208)?;
                    pc = 0x00193208;
                    continue;
                }
                0x00193208 => {
                    c.cycles += 9;
                    c.g[A0][0] = 0x460000;
                    c.g[RA][0] = sx(0x00193214);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x308));
                    call_ptr(c, 0x00317670, 0x00193214)?;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x00193220);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x00193220)?;
                    c.g[A2][0] = c.g[V0][0];
                    let t = c.g[A2][0] == 0u64;
                    c.g[A1][0] = 0u64;
                    if t {
                        pc = 0x0019325c;
                        continue;
                    }
                    pc = 0x0019322c;
                    continue;
                }
                0x0019322c => {
                    c.cycles += 7;
                    c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x00193240);
                    c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x00193240)?;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x1680));
                    if t {
                        pc = 0x00193260;
                        continue;
                    }
                    pc = 0x00193248;
                    continue;
                }
                0x00193248 => {
                    c.cycles += 5;
                    c.g[A1][0] = 0u64;
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x0019325c);
                    c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x0019325c)?;
                    pc = 0x0019325c;
                    continue;
                }
                0x0019325c => {
                    c.cycles += 1;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x1680));
                    pc = 0x00193260;
                    continue;
                }
                0x00193260 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.g[V0][0] ^ 0x1;
                    let t = c.g[V0][0] != 0u64;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xb0));
                    if t {
                        pc = 0x001932e0;
                        continue;
                    }
                    pc = 0x0019326c;
                    continue;
                }
                0x0019326c => {
                    c.cycles += 9;
                    c.g[A0][0] = 0x4a0000;
                    c.g[RA][0] = sx(0x00193278);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1588));
                    call_ptr(c, 0x00317670, 0x00193278)?;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x00193284);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x00193284)?;
                    c.g[A2][0] = c.g[V0][0];
                    let t = c.g[A2][0] == 0u64;
                    c.g[A1][0] = 0u64;
                    if t {
                        pc = 0x001932a4;
                        continue;
                    }
                    pc = 0x00193290;
                    continue;
                }
                0x00193290 => {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x001932a4);
                    c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001932a4)?;
                    pc = 0x001932a4;
                    continue;
                }
                0x001932a4 => {
                    c.cycles += 9;
                    c.g[A0][0] = 0x460000;
                    c.g[RA][0] = sx(0x001932b0);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x2f8));
                    call_ptr(c, 0x00317670, 0x001932b0)?;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x001932bc);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x001932bc)?;
                    c.g[A2][0] = c.g[V0][0];
                    let t = c.g[A2][0] == 0u64;
                    c.g[A1][0] = 0u64;
                    if t {
                        pc = 0x001932dc;
                        continue;
                    }
                    pc = 0x001932c8;
                    continue;
                }
                0x001932c8 => {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x001932dc);
                    c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001932dc)?;
                    pc = 0x001932dc;
                    continue;
                }
                0x001932dc => {
                    c.cycles += 1;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xb0));
                    pc = 0x001932e0;
                    continue;
                }
                0x001932e0 => {
                    c.cycles += 11;
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0xa0));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x90));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x20));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xc0));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x00192d80, 0x0019330c);
                    return Ok(());
                }
            }
        }
    });
}

/// Stride of one `cBraggingRightsMenu` entry (the row tables use `* 0x34`).
pub(crate) const OC851_MENU_STRIDE: u32 = 0x34;

/// `int cFEStateBraggingRights_handleMessage(self, int msg, data)` (0x1941b0):
/// the message switch of the Bragging Rights screen. Messages 0xee..0x113
/// index a jump table at 0x45ff40; the cases are row selection (251), list
/// box selection (252), confirm (253), unconfirm and prompt (254), the
/// network back-outs (238, 241, 248, 250, 274, 275) and the chat/online main
/// menu switch (268). Everything else goes to `NetFEState` (0x1a8e40).
///
/// The generated body has a resume twin; this entry keeps the guard.
pub fn bragging_rights_v31(c: &mut Cpu) {
    if c.pc != 0x0019_41b0 {
        return bragging_rights_v31_resume(c);
    }
    guest(c, |c| {
        loop {
            c.cycles += 12;
            let frame = Frame::open(c, 0x70);
            c.g[V1][0] = sx(r32(c, A1).wrapping_sub(0xee));
            frame.save(c, 17, 0x50);
            c.g[V0][0] = (c.g[V1][0] < 0x26) as u64;
            frame.save(c, 18, 0x40);
            c.g[S1][0] = c.g[A0][0];
            frame.save(c, 16, 0x60);
            c.g[S2][0] = c.g[A2][0];
            frame.save(c, 19, 0x30);
            frame.save(c, 20, 0x20);
            let in_range = c.g[V0][0] != 0;
            frame.save_ra(c, 0x10);
            // Tail entry: 2 = 0x194418 (v0 = 0, then 1), 1 = 0x19441c, 0 = 0x194420.
            let tail: u8;
            let mut target = 0x0019_4404u32;
            if in_range {
                c.cycles += 7;
                c.g[V0][0] = 0x0046_0000;
                c.g[V1][0] = sx(r32(c, V1) << 2);
                c.g[V0][0] = sx(r32(c, V0).wrapping_sub(0xc0));
                c.g[V1][0] = sx(r32(c, V1).wrapping_add(r32(c, V0)));
                c.g[A0][0] = Addr(r32(c, V1)).lw(c);
                target = r32(c, A0);
            }
            match target {
                0x0019_41b0 => {
                    if event_due(c) {
                        deliver_event_here(c, 0x0019_41b0);
                    }
                    continue;
                }
                // Message 251: select an entry of the player's menu.
                0x0019_41fc => {
                    c.cycles += 9;
                    c.g[V0][0] = Addr(r32(c, S2).wrapping_add(8)).lw(c);
                    c.g[V1][0] = OC851_MENU_STRIDE as u64;
                    c.g[A1][0] = Addr(r32(c, S2).wrapping_add(0xc)).lbu(c);
                    c.mult(0, 4, 2, 3);
                    c.g[V0][0] = sx(r32(c, A0).wrapping_add(r32(c, S1)));
                    c.g[A0][0] = Addr(r32(c, V0).wrapping_add(0x6d0)).lw(c);
                    call_ptr(c, 0x0039_b960, 0x0019_4218)?;
                    c.g[V0][0] = 0;
                    tail = 1;
                }
                // Message 252: choose a list box entry by key.
                0x0019_4220 => {
                    c.cycles += 14;
                    c.g[V1][0] = Addr(r32(c, S2).wrapping_add(8)).lw(c);
                    c.g[S0][0] = OC851_MENU_STRIDE as u64;
                    c.g[V0][0] = Addr(r32(c, S2).wrapping_add(0xc)).lw(c);
                    c.g[A2][0] = c.g[SP][0];
                    c.mult(0, 4, 3, 16);
                    c.g[A1][0] = Addr(r32(c, S2).wrapping_add(0x10)).lw(c);
                    c.g[V0][0] = sx(r32(c, V0) << 2);
                    c.g[V1][0] = sx(r32(c, A0).wrapping_add(r32(c, S1)));
                    c.g[V1][0] = sx(r32(c, V1).wrapping_add(r32(c, V0)));
                    c.g[S3][0] = Addr(r32(c, V1).wrapping_add(0x6d8)).lw(c);
                    c.g[A0][0] = c.g[S3][0];
                    call_ptr(c, 0x0039_a768, 0x0019_4250)?;
                    let found = c.g[V0][0] != 0;
                    c.g[A1][0] = Addr(sp(c)).lbu(c);
                    if !found {
                        tail = 2;
                    } else {
                        c.cycles += 14;
                        c.g[A0][0] = c.g[S3][0];
                        call_ptr(c, 0x0039_a7a8, 0x0019_4260)?;
                        c.g[A0][0] = Addr(r32(c, S2).wrapping_add(8)).lw(c);
                        c.g[A1][0] = c.g[S3][0];
                        c.mult(0, 4, 4, 16);
                        c.g[A0][0] = sx(r32(c, A0).wrapping_add(0x6d0));
                        c.g[A0][0] = sx(r32(c, S1).wrapping_add(r32(c, A0)));
                        Callee {
                            addr: 0x0019_2918,
                            f: ee::s02::f_00192918,
                        }
                        .call(c, 0x0019_4278)?;
                        c.g[V1][0] = Addr(r32(c, S1).wrapping_add(0x738)).lw(c);
                        c.g[A0][0] = 0xffff_ffff_ffff_ffff;
                        c.g[V1][0] = sx(r32(c, V1).wrapping_add(r32(c, V0)));
                        c.g[S4][0] = Addr(r32(c, V1)).lb(c);
                        let none = c.g[S4][0] == c.g[A0][0];
                        c.g[V0][0] = 0;
                        if none {
                            tail = 1;
                        } else {
                            c.cycles += 10;
                            c.g[S0][0] = Addr(r32(c, S2).wrapping_add(8)).lw(c);
                            c.g[A0][0] = c.g[S3][0];
                            call_ptr(c, 0x0039_a738, 0x0019_429c)?;
                            c.g[A0][0] = c.g[S1][0];
                            c.g[A1][0] = c.g[S0][0];
                            c.g[A2][0] = c.g[S4][0];
                            c.g[A3][0] = c.g[V0][0];
                            Callee {
                                addr: 0x0019_3de0,
                                f: ee::s02::f_00193de0,
                            }
                            .call(c, 0x0019_42b0)?;
                            c.g[V0][0] = 0;
                            tail = 1;
                        }
                    }
                }
                // Message 253: mark the player's menu confirmed.
                0x0019_42b8 => {
                    c.cycles += 11;
                    c.g[A0][0] = Addr(r32(c, S2).wrapping_add(8)).lw(c);
                    c.g[V0][0] = OC851_MENU_STRIDE as u64;
                    c.g[A1][0] = 1;
                    c.mult(0, 4, 4, 2);
                    c.g[A0][0] = sx(r32(c, A0).wrapping_add(0x6d0));
                    c.g[A0][0] = sx(r32(c, S1).wrapping_add(r32(c, A0)));
                    Callee {
                        addr: 0x0019_2740,
                        f: ee::s02::f_00192740,
                    }
                    .call(c, 0x0019_42d4)?;
                    c.g[A0][0] = c.g[S1][0];
                    Callee {
                        addr: 0x0019_4080,
                        f: ee::s02::f_00194080,
                    }
                    .call(c, 0x0019_42dc)?;
                    c.g[V0][0] = 0;
                    tail = 1;
                }
                // Messages 238, 241, 248, 250, 274, 275: network back-outs.
                0x0019_42e4 => {
                    c.cycles += 4;
                    c.g[A0][0] = c.g[S1][0];
                    call_ptr(c, 0x001a_b288, 0x0019_42ec)?;
                    c.g[V0][0] = 0;
                    tail = 1;
                }
                // Message 268: switch to the chat room or the online main menu.
                0x0019_42f4 => {
                    c.cycles += 4;
                    c.g[A0][0] = Addr(r32(c, GP).wrapping_sub(0xc8)).lw(c);
                    call_ptr(c, 0x0025_da90, 0x0019_42fc)?;
                    let lobby = c.g[V0][0] != 0;
                    c.g[A1][0] = 0x0046_0000;
                    if lobby {
                        c.cycles += 10;
                        c.g[A0][0] = 0x73c;
                        c.g[A1][0] = sx(r32(c, A1).wrapping_sub(0xf0));
                        c.g[A2][0] = 0;
                        c.g[A3][0] = 0;
                        call_ptr(c, 0x0031_7d70, 0x0019_4318)?;
                        c.g[A1][0] = Addr(r32(c, S1).wrapping_add(0x10)).lw(c);
                        c.g[A0][0] = c.g[V0][0];
                        call_ptr(c, 0x001b_1f88, 0x0019_4324)?;
                        c.g[A0][0] = c.g[S1][0];
                    } else {
                        c.cycles += 10;
                        c.g[A1][0] = 0x0046_0000;
                        c.g[A0][0] = 0x6d0;
                        c.g[A1][0] = sx(r32(c, A1).wrapping_sub(0xd8));
                        c.g[A2][0] = 0;
                        c.g[A3][0] = 0;
                        call_ptr(c, 0x0031_7d70, 0x0019_4344)?;
                        c.g[A1][0] = Addr(r32(c, S1).wrapping_add(0x10)).lw(c);
                        c.g[A0][0] = c.g[V0][0];
                        call_ptr(c, 0x001b_fbb8, 0x0019_4350)?;
                        c.g[A0][0] = c.g[S1][0];
                    }
                    c.cycles += 4;
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x001a_8a40, 0x0019_435c)?;
                    c.g[V0][0] = 0;
                    tail = 1;
                }
                // Message 254: unconfirm, enable the items, play the frame.
                0x0019_4364 => {
                    c.cycles += 22;
                    c.g[A0][0] = Addr(r32(c, S2).wrapping_add(8)).lw(c);
                    c.g[S0][0] = OC851_MENU_STRIDE as u64;
                    c.g[A1][0] = 0;
                    c.mult(0, 4, 4, 16);
                    c.g[A0][0] = sx(r32(c, A0).wrapping_add(0x6d0));
                    c.g[A0][0] = sx(r32(c, S1).wrapping_add(r32(c, A0)));
                    Callee {
                        addr: 0x0019_2740,
                        f: ee::s02::f_00192740,
                    }
                    .call(c, 0x0019_4380)?;
                    c.g[A0][0] = Addr(r32(c, S2).wrapping_add(8)).lw(c);
                    c.g[A1][0] = Addr(r32(c, S1).wrapping_add(0x40)).lw(c);
                    c.mult(0, 4, 4, 16);
                    c.g[A0][0] = sx(r32(c, A0).wrapping_add(0x6d0));
                    c.g[A0][0] = sx(r32(c, S1).wrapping_add(r32(c, A0)));
                    Callee {
                        addr: 0x0019_2970,
                        f: ee::s02::f_00192970,
                    }
                    .call(c, 0x0019_4398)?;
                    c.g[V0][0] = Addr(r32(c, S2).wrapping_add(8)).lw(c);
                    c.g[A1][0] = 0;
                    c.mult(0, 3, 2, 16);
                    c.g[V0][0] = sx(r32(c, V1).wrapping_add(r32(c, S1)));
                    c.g[A0][0] = Addr(r32(c, V0).wrapping_add(0x6d0)).lw(c);
                    call_ptr(c, 0x0039_b960, 0x0019_43b0)?;
                    c.g[V0][0] = Addr(r32(c, S2).wrapping_add(8)).lw(c);
                    c.g[A0][0] = 0x004a_0000;
                    if c.g[V0][0] != 0 {
                        c.cycles += 1;
                        c.g[A0][0] = sx(r32(c, A0).wrapping_add(0x17b0));
                    } else {
                        c.cycles += 3;
                        c.g[A0][0] = 0x004a_0000;
                        c.g[A0][0] = sx(r32(c, A0).wrapping_add(0x1788));
                    }
                    c.cycles += 9;
                    call_ptr(c, 0x0031_7670, 0x0019_43d4)?;
                    c.g[A0][0] = Addr(r32(c, S1).wrapping_add(0x40)).lw(c);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039_c778, 0x0019_43e0)?;
                    c.g[A1][0] = c.g[V0][0];
                    c.g[V0][0] = 0xffff;
                    let missing = c.g[A1][0] == c.g[V0][0];
                    c.g[A1][0] &= 0xffff;
                    if missing {
                        tail = 2;
                    } else {
                        c.cycles += 5;
                        c.g[A0][0] = Addr(r32(c, S1).wrapping_add(0x40)).lw(c);
                        c.g[A2][0] = 1;
                        call_ptr(c, 0x0039_c870, 0x0019_43fc)?;
                        c.g[V0][0] = 0;
                        tail = 1;
                    }
                }
                // Anything else (the default of the jump table): the network state.
                _ if target == 0x0019_4404 => {
                    c.cycles += 5;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[A2][0] = c.g[S2][0];
                    call_ptr(c, 0x001a_8e40, 0x0019_4410)?;
                    frame.restore(c, 16, 0x60);
                    tail = 0;
                }
                _ => {
                    c.jump_out(target, 0x0019_41b0, 0x0019_443c);
                    return Err(crate::call::Unwound);
                }
            }
            if tail >= 2 {
                c.cycles += 1;
                c.g[V0][0] = 0;
            }
            if tail >= 1 {
                c.cycles += 1;
                frame.restore(c, 16, 0x60);
            }
            c.cycles += 7;
            frame.restore(c, 17, 0x50);
            frame.restore(c, 18, 0x40);
            frame.restore(c, 19, 0x30);
            frame.restore(c, 20, 0x20);
            frame.restore_ra(c, 0x10);
            frame.close(c);
            return Ok(());
        }
    })
}

/// Native resume of `bragging_rights_v31` (converted from the `entries` body): any entry
/// other than 0x001941b0, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn bragging_rights_v31_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x001941b0 => {
                    c.cycles += 12;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x70));
                    c.g[V1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0xee));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.g[V0][0] = (c.g[V1][0] < 0x26u64) as u64;
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.g[S1][0] = c.g[A0][0];
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.g[S2][0] = c.g[A2][0];
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x20));
                    let t = c.g[V0][0] == 0u64;
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x10), c.g[RA][0]);
                    if t {
                        pc = 0x00194404;
                        continue;
                    }
                    pc = 0x001941e0;
                    continue;
                }
                0x001941e0 => {
                    c.cycles += 7;
                    c.g[V0][0] = 0x460000;
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0xc0));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[A0][0] as u32;

                    pc = t;
                    continue;
                }
                0x001941fc => {
                    c.cycles += 9;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = 0x34;
                    c.g[A1][0] = c.lbu((c.g[S2][0] as u32).wrapping_add(0xc));
                    c.mult(0, 4, 2, 3);
                    c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[S1][0] as u32));
                    c.g[RA][0] = sx(0x00194218);
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x6d0));
                    call_ptr(c, 0x0039b960, 0x00194218)?;
                    let t = true;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x0019441c;
                        continue;
                    }
                    pc = 0x00194220;
                    continue;
                }
                0x00194220 => {
                    c.cycles += 14;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x8));
                    c.g[S0][0] = 0x34;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0xc));
                    c.g[A2][0] = c.g[SP][0];
                    c.mult(0, 4, 3, 16);
                    c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x10));
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[S1][0] as u32));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[S3][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x6d8));
                    c.g[RA][0] = sx(0x00194250);
                    c.g[A0][0] = c.g[S3][0];
                    call_ptr(c, 0x0039a768, 0x00194250)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A1][0] = c.lbu(c.g[SP][0] as u32);
                    if t {
                        pc = 0x00194418;
                        continue;
                    }
                    pc = 0x00194258;
                    continue;
                }
                0x00194258 => {
                    c.cycles += 14;
                    c.g[RA][0] = sx(0x00194260);
                    c.g[A0][0] = c.g[S3][0];
                    call_ptr(c, 0x0039a7a8, 0x00194260)?;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x8));
                    c.g[A1][0] = c.g[S3][0];
                    c.mult(0, 4, 4, 16);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x6d0));
                    c.g[RA][0] = sx(0x00194278);
                    c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    Callee {
                        addr: 0x00192918,
                        f: ee::s02::cFEStateBraggingRights_FindRowIndex,
                    }
                    .call(c, 0x00194278)?;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x738));
                    c.g[A0][0] = 0xffffffffffffffff;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[S4][0] = c.lb(c.g[V1][0] as u32);
                    let t = c.g[S4][0] == c.g[A0][0];
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x0019441c;
                        continue;
                    }
                    pc = 0x00194290;
                    continue;
                }
                0x00194290 => {
                    c.cycles += 10;
                    c.g[S0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x8));
                    c.g[RA][0] = sx(0x0019429c);
                    c.g[A0][0] = c.g[S3][0];
                    call_ptr(c, 0x0039a738, 0x0019429c)?;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[A1][0] = c.g[S0][0];
                    c.g[A2][0] = c.g[S4][0];
                    c.g[RA][0] = sx(0x001942b0);
                    c.g[A3][0] = c.g[V0][0];
                    Callee {
                        addr: 0x00193de0,
                        f: ee::s02::cFEStateBraggingRights_DispatchRowAction,
                    }
                    .call(c, 0x001942b0)?;
                    let t = true;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x0019441c;
                        continue;
                    }
                    pc = 0x001942b8;
                    continue;
                }
                0x001942b8 => {
                    c.cycles += 11;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = 0x34;
                    c.g[A1][0] = 0x1;
                    c.mult(0, 4, 4, 2);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x6d0));
                    c.g[RA][0] = sx(0x001942d4);
                    c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    Callee {
                        addr: 0x00192740,
                        f: ee::s02::cFEStateBraggingRights_SetRowsVisible,
                    }
                    .call(c, 0x001942d4)?;
                    c.g[RA][0] = sx(0x001942dc);
                    c.g[A0][0] = c.g[S1][0];
                    Callee {
                        addr: 0x00194080,
                        f: ee::s02::cFEStateBraggingRights_StartWaitAnim,
                    }
                    .call(c, 0x001942dc)?;
                    let t = true;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x0019441c;
                        continue;
                    }
                    pc = 0x001942e4;
                    continue;
                }
                0x001942e4 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x001942ec);
                    c.g[A0][0] = c.g[S1][0];
                    call_ptr(c, 0x001ab288, 0x001942ec)?;
                    let t = true;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x0019441c;
                        continue;
                    }
                    pc = 0x001942f4;
                    continue;
                }
                0x001942f4 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x001942fc);
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0xc8));
                    call_ptr(c, 0x0025da90, 0x001942fc)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A1][0] = 0x460000;
                    if t {
                        pc = 0x0019432c;
                        continue;
                    }
                    pc = 0x00194304;
                    continue;
                }
                0x00194304 => {
                    c.cycles += 10;
                    c.g[A0][0] = 0x73c;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0xf0));
                    c.g[A2][0] = 0u64;
                    c.g[RA][0] = sx(0x00194318);
                    c.g[A3][0] = 0u64;
                    call_ptr(c, 0x00317d70, 0x00194318)?;
                    c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x10));
                    c.g[RA][0] = sx(0x00194324);
                    c.g[A0][0] = c.g[V0][0];
                    call_ptr(c, 0x001b1f88, 0x00194324)?;
                    let t = true;
                    c.g[A0][0] = c.g[S1][0];
                    if t {
                        pc = 0x00194354;
                        continue;
                    }
                    pc = 0x0019432c;
                    continue;
                }
                0x0019432c => {
                    c.cycles += 10;
                    c.g[A1][0] = 0x460000;
                    c.g[A0][0] = 0x6d0;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0xd8));
                    c.g[A2][0] = 0u64;
                    c.g[RA][0] = sx(0x00194344);
                    c.g[A3][0] = 0u64;
                    call_ptr(c, 0x00317d70, 0x00194344)?;
                    c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x10));
                    c.g[RA][0] = sx(0x00194350);
                    c.g[A0][0] = c.g[V0][0];
                    call_ptr(c, 0x001bfbb8, 0x00194350)?;
                    c.g[A0][0] = c.g[S1][0];
                    pc = 0x00194354;
                    continue;
                }
                0x00194354 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0019435c);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x001a8a40, 0x0019435c)?;
                    let t = true;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x0019441c;
                        continue;
                    }
                    pc = 0x00194364;
                    continue;
                }
                0x00194364 => {
                    c.cycles += 22;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x8));
                    c.g[S0][0] = 0x34;
                    c.g[A1][0] = 0u64;
                    c.mult(0, 4, 4, 16);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x6d0));
                    c.g[RA][0] = sx(0x00194380);
                    c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    Callee {
                        addr: 0x00192740,
                        f: ee::s02::cFEStateBraggingRights_SetRowsVisible,
                    }
                    .call(c, 0x00194380)?;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x8));
                    c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
                    c.mult(0, 4, 4, 16);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x6d0));
                    c.g[RA][0] = sx(0x00194398);
                    c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    Callee {
                        addr: 0x00192970,
                        f: ee::s02::cFEStateBraggingRights_HideUnusedRows,
                    }
                    .call(c, 0x00194398)?;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x8));
                    c.g[A1][0] = 0u64;
                    c.mult(0, 3, 2, 16);
                    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[S1][0] as u32));
                    c.g[RA][0] = sx(0x001943b0);
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x6d0));
                    call_ptr(c, 0x0039b960, 0x001943b0)?;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x8));

                    if c.g[V0][0] != 0u64 {
                        c.g[A0][0] = 0x4a0000;
                        pc = 0x001943c8;
                        continue;
                    }
                    pc = 0x001943bc;
                    continue;
                }
                0x001943bc => {
                    c.cycles += 3;
                    c.g[A0][0] = 0x4a0000;
                    let t = true;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1788));
                    if t {
                        pc = 0x001943cc;
                        continue;
                    }
                    pc = 0x001943c8;
                    continue;
                }
                0x001943c8 => {
                    c.cycles += 1;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x17b0));
                    pc = 0x001943cc;
                    continue;
                }
                0x001943cc => {
                    c.cycles += 9;
                    c.g[RA][0] = sx(0x001943d4);
                    call_ptr(c, 0x00317670, 0x001943d4)?;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x001943e0);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039c778, 0x001943e0)?;
                    c.g[A1][0] = c.g[V0][0];
                    c.g[V0][0] = 0xffff;
                    let t = c.g[A1][0] == c.g[V0][0];
                    c.g[A1][0] = c.g[A1][0] & 0xffff;
                    if t {
                        pc = 0x00194418;
                        continue;
                    }
                    pc = 0x001943f0;
                    continue;
                }
                0x001943f0 => {
                    c.cycles += 5;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x001943fc);
                    c.g[A2][0] = 0x1;
                    call_ptr(c, 0x0039c870, 0x001943fc)?;
                    let t = true;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x0019441c;
                        continue;
                    }
                    pc = 0x00194404;
                    continue;
                }
                0x00194404 => {
                    c.cycles += 5;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x00194410);
                    c.g[A2][0] = c.g[S2][0];
                    call_ptr(c, 0x001a8e40, 0x00194410)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x60));
                    if t {
                        pc = 0x00194420;
                        continue;
                    }
                    pc = 0x00194418;
                    continue;
                }
                0x00194418 => {
                    c.cycles += 1;
                    c.g[V0][0] = 0u64;
                    pc = 0x0019441c;
                    continue;
                }
                0x0019441c => {
                    c.cycles += 1;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x60));
                    pc = 0x00194420;
                    continue;
                }
                0x00194420 => {
                    c.cycles += 7;
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x10));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x70));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x001941b0, 0x0019443c);
                    return Ok(());
                }
            }
        }
    });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::fakes::machine;

    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    use ssx3_ee as ee;

    // -----------------------------------------------------------------------
    // 0x39e4c0 UIState_OnActivate.

    // ------------------------------------------------------------ FE states

    // ---------------------------------------------------- bragging rights

    use crate::difftest::check_lohi;
    use crate::difftest::elf_image;
    use crate::difftest::fakes;

    use crate::difftest::put_words;
    use crate::difftest::Rng;

    use std::sync::atomic::AtomicUsize;

    pub(crate) const OC848_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC848_SELF: u32 = DATA + 0x1_0000;

    pub(crate) const OC848_SCREEN: u32 = DATA + 0x2_0000;

    pub(crate) const OC848_OBJ: u32 = DATA + 0x3_0000;

    pub(crate) const OC848_VT: u32 = DATA + 0x4_0000;

    pub(crate) const OC848_LISTS: u32 = DATA + 0x5_0000;

    pub(crate) const OC848_ZEROS: u32 = DATA + 0x6_0000;

    pub(crate) const OC848_ENGINE: u32 = DATA + 0x7_0000;

    /// The miss hook of the fixture: logs every call like the plain fake and
    /// gives `addNewScreen` a screen (or none) and `UIScreen_FindObject` a
    /// widget with a vtable (or none), so the body's pointer chasing stays in
    /// the fixture's data.
    pub(crate) fn oc848_hook(c: &mut Cpu, target: u32) {
        let ra = c.g[RA][0] as u32;
        let n = c.bus.read32(fakes::LOG_COUNT);
        let salt = c.bus.read32(OC848_CTRL) as u64;
        fakes::fake_call(c, target);
        if c.pc != ra {
            return;
        }
        match target {
            0x0039_7cc0 => {
                c.g[V0][0] = if salt & 1 == 1 {
                    0
                } else {
                    OC848_SCREEN as u64
                };
            }
            0x0039_d860 => {
                c.g[V0][0] = if fakes::mix(salt.wrapping_add(n as u64)) >> 7 & 3 == 0 {
                    0
                } else {
                    (OC848_OBJ + (n % 8) * 0x40) as u64
                };
            }
            _ => {}
        }
    }

    pub(crate) const OC848_GATE: u32 = OC848_CTRL + 4;

    pub(crate) const OC848_MAGIC: u32 = 0x4f43_3834;

    macro_rules! oc848_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC848_GATE) != OC848_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc848_hook(c, $addr);
                }
            )*
            /// Gated fakes of the callees (and of the file-load request they
            /// would reach), active only when the fixture writes the magic word.
            pub(crate) fn oc848_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc848_fakes!(
        (
            oc848_fk_00397cc0,
            OC848_PREV_00397CC0,
            ee::s13::OVERRIDE_00397CC0,
            ee::s13::f_00397cc0__generated,
            0x00397CC0
        ),
        (
            oc848_fk_0039c870,
            OC848_PREV_0039C870,
            ee::s13::OVERRIDE_0039C870,
            ee::s13::f_0039c870__generated,
            0x0039C870
        ),
        (
            oc848_fk_0039d860,
            OC848_PREV_0039D860,
            ee::s13::OVERRIDE_0039D860,
            ee::s13::f_0039d860__generated,
            0x0039D860
        ),
        (
            oc848_fk_003a1000,
            OC848_PREV_003A1000,
            ee::s13::OVERRIDE_003A1000,
            ee::s13::f_003a1000__generated,
            0x003A1000
        ),
        (
            oc848_fk_0039a568,
            OC848_PREV_0039A568,
            ee::s13::OVERRIDE_0039A568,
            ee::s13::f_0039a568__generated,
            0x0039A568
        ),
        (
            oc848_fk_0039a3f8,
            OC848_PREV_0039A3F8,
            ee::s13::OVERRIDE_0039A3F8,
            ee::s13::f_0039a3f8__generated,
            0x0039A3F8
        ),
        (
            oc848_fk_0039a768,
            OC848_PREV_0039A768,
            ee::s13::OVERRIDE_0039A768,
            ee::s13::f_0039a768__generated,
            0x0039A768
        ),
        (
            oc848_fk_0039a7a8,
            OC848_PREV_0039A7A8,
            ee::s13::OVERRIDE_0039A7A8,
            ee::s13::f_0039a7a8__generated,
            0x0039A7A8
        ),
        (
            oc848_fk_00317670,
            OC848_PREV_00317670,
            ee::s10::OVERRIDE_00317670,
            ee::s10::f_00317670__generated,
            0x00317670
        ),
        (
            oc848_fk_0014dc80,
            OC848_PREV_0014DC80,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated,
            0x0014DC80
        ),
        (
            oc848_fk_0014dd58,
            OC848_PREV_0014DD58,
            ee::s01::OVERRIDE_0014DD58,
            ee::s01::f_0014dd58__generated,
            0x0014DD58
        ),
        (
            oc848_fk_003de670,
            OC848_PREV_003DE670,
            ee::s14::OVERRIDE_003DE670,
            ee::s14::f_003de670__generated,
            0x003DE670
        ),
    );

    /// `cFEStateBraggingRights_Init`: every game event (the six jump table
    /// cases, out-of-range events and a corrupt table entry), with and
    /// without a screen, the attribute bit that hides the menus, found and
    /// missing widgets, net play on and off, and the unwinds of its calls.
    #[test]
    fn cfe_state_bragging_rights_init_matches() {
        let table: [u32; 6] = [
            0x0019_2e60,
            0x0019_2e6c,
            0x0019_2e84,
            0x0019_2e78,
            0x0019_2e90,
            0x0019_2e9c,
        ];
        oc848_install_fakes();
        crate::difftest::check(
            ee::s02::f_00192d80__generated,
            cfe_state_bragging_rights_init,
            300,
            &|c, seed| {
                let mut r = machine(c, seed, 0x0848_192d, 90);
                c.hooks.miss = oc848_hook;
                c.bus.write32(OC848_GATE, OC848_MAGIC);
                elf_image(c);
                c.pc = 0x0019_2d80;
                c.bus.write32(OC848_CTRL, r.next_u32());
                if seed % 5 == 1 {
                    let salt = c.bus.read32(OC848_CTRL) | 1;
                    c.bus.write32(OC848_CTRL, salt);
                } else {
                    let salt = c.bus.read32(OC848_CTRL) & !1;
                    c.bus.write32(OC848_CTRL, salt);
                }
                c.g[A0][0] = sx(OC848_SELF);
                c.bus.write32(OC848_SELF + 0x10, OC848_ENGINE);
                c.bus
                    .write32(OC848_SELF + 0x1c, if seed % 3 == 0 { 0x10 } else { 0 });
                // The two player menus: child list heads in zeroed memory.
                for menu in [0x6d0u32, 0x704] {
                    c.bus.write32(OC848_SELF + menu + 8, OC848_ZEROS);
                }
                // The list box pointers (`self + 0x6d8 + player * 0x34 + row * 4`).
                for i in 0..0x24u32 {
                    c.bus
                        .write32(OC848_SELF + 0x6d8 + 4 * i, OC848_LISTS + 0x10 * i);
                }
                // Vtables of the widgets the fake `FindObject` returns.
                for n in 0..8u32 {
                    c.bus.write32(OC848_OBJ + n * 0x40 + 8, OC848_VT);
                }
                for (off, i) in [(0x40u32, 0u32), (0x48, 1)] {
                    c.bus.write16(OC848_VT + off, 0);
                    c.bus.write32(OC848_VT + off + 4, fakes::FAKE + 0x10 * i);
                }
                put_words(c, 0x0045_fd20, &table);
                let event = seed % 8;
                c.bus.write8(0x0053_5c12, event as u8);
                if seed % 29 == 0 && event < 6 {
                    c.bus.write32(0x0045_fd20 + 4 * event, 0x0019_2e00);
                }
                c.bus.write32(GAME_GP.wrapping_sub(0x1680), (seed / 8) % 2);
            },
        );
    }

    /// Gate of the oc851 fakes (a magic word in the machine's RAM) and the
    /// mailbox of forced results, one word per callee at `OC851_MAIL + (addr & 0xffc)`.
    pub(crate) const OC851_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC851_MAIL: u32 = OC851_CTRL + 0x100;

    pub(crate) const OC851_MAGIC: u32 = 0x4f43_3835;

    /// Fixture objects (clear of the fakes' result pointers at `DATA..DATA+0x40000`).
    pub(crate) const OC851_SELF: u32 = DATA + 0x8_1000;

    pub(crate) const OC851_OBJ2: u32 = DATA + 0x8_3000;

    pub(crate) const OC851_MAP: u32 = DATA + 0x8_4000;

    pub(crate) const OC851_LISTBOX: u32 = DATA + 0x8_5000;

    pub(crate) const OC851_IFACE: u32 = DATA + 0x8_6000;

    /// A forced result for a callee: 0 default pointer, 1 return 0, 2 return
    /// 0xffff, 3 return 1.
    pub(crate) fn oc851_mail(c: &mut Cpu, addr: u32, v: u32) {
        c.bus.write32(OC851_MAIL + (addr & 0xffc), v);
    }

    /// The fake callee: logs like `fakes::fake_call`, then applies the mailbox.
    pub(crate) fn oc851_fake_call(c: &mut Cpu, addr: u32) {
        let ra = c.g[RA][0] as u32;
        let mail = c.bus.read32(OC851_MAIL + (addr & 0xffc));
        fakes::fake_call(c, addr);
        if c.pc == ra {
            match mail {
                1 => c.g[V0][0] = 0,
                2 => c.g[V0][0] = 0xffff,
                3 => c.g[V0][0] = 1,
                _ => {}
            }
        }
    }

    macro_rules! oc851_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC851_CTRL) != OC851_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc851_fake_call(c, $addr);
                }
            )*
            pub(crate) fn oc851_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc851_fakes!(
        (
            oc851_fake_194440,
            OC851_PREV_194440,
            ee::s02::OVERRIDE_00194440,
            ee::s02::f_00194440__generated,
            0x0019_4440
        ),
        (
            oc851_fake_192740,
            OC851_PREV_192740,
            ee::s02::OVERRIDE_00192740,
            ee::s02::f_00192740__generated,
            0x0019_2740
        ),
        (
            oc851_fake_194080,
            OC851_PREV_194080,
            ee::s02::OVERRIDE_00194080,
            ee::s02::f_00194080__generated,
            0x0019_4080
        ),
        (
            oc851_fake_39b960,
            OC851_PREV_39B960,
            ee::s13::OVERRIDE_0039B960,
            ee::s13::f_0039b960__generated,
            0x0039_b960
        ),
        (
            oc851_fake_39a768,
            OC851_PREV_39A768,
            ee::s13::OVERRIDE_0039A768,
            ee::s13::f_0039a768__generated,
            0x0039_a768
        ),
        (
            oc851_fake_39a7a8,
            OC851_PREV_39A7A8,
            ee::s13::OVERRIDE_0039A7A8,
            ee::s13::f_0039a7a8__generated,
            0x0039_a7a8
        ),
        (
            oc851_fake_39a738,
            OC851_PREV_39A738,
            ee::s13::OVERRIDE_0039A738,
            ee::s13::f_0039a738__generated,
            0x0039_a738
        ),
        (
            oc851_fake_39c778,
            OC851_PREV_39C778,
            ee::s13::OVERRIDE_0039C778,
            ee::s13::f_0039c778__generated,
            0x0039_c778
        ),
        (
            oc851_fake_39c870,
            OC851_PREV_39C870,
            ee::s13::OVERRIDE_0039C870,
            ee::s13::f_0039c870__generated,
            0x0039_c870
        ),
        (
            oc851_fake_39d860,
            OC851_PREV_39D860,
            ee::s13::OVERRIDE_0039D860,
            ee::s13::f_0039d860__generated,
            0x0039_d860
        ),
        (
            oc851_fake_39e4c0,
            OC851_PREV_39E4C0,
            ee::s13::OVERRIDE_0039E4C0,
            ee::s13::f_0039e4c0__generated,
            0x0039_e4c0
        ),
        (
            oc851_fake_39f400,
            OC851_PREV_39F400,
            ee::s13::OVERRIDE_0039F400,
            ee::s13::f_0039f400__generated,
            0x0039_f400
        ),
        (
            oc851_fake_25da90,
            OC851_PREV_25DA90,
            ee::s06::OVERRIDE_0025DA90,
            ee::s06::f_0025da90__generated,
            0x0025_da90
        ),
        (
            oc851_fake_317670,
            OC851_PREV_317670,
            ee::s10::OVERRIDE_00317670,
            ee::s10::f_00317670__generated,
            0x0031_7670
        ),
        (
            oc851_fake_317d70,
            OC851_PREV_317D70,
            ee::s10::OVERRIDE_00317D70,
            ee::s10::f_00317d70__generated,
            0x0031_7d70
        ),
        (
            oc851_fake_1d22f0,
            OC851_PREV_1D22F0,
            ee::s04::OVERRIDE_001D22F0,
            ee::s04::f_001d22f0__generated,
            0x001d_22f0
        ),
        (
            oc851_fake_1d2598,
            OC851_PREV_1D2598,
            ee::s04::OVERRIDE_001D2598,
            ee::s04::f_001d2598__generated,
            0x001d_2598
        ),
        (
            oc851_fake_1bfbb8,
            OC851_PREV_1BFBB8,
            ee::s03::OVERRIDE_001BFBB8,
            ee::s03::f_001bfbb8__generated,
            0x001b_fbb8
        ),
    );

    /// The machine with the fakes switched on and random mailbox answers for
    /// the callees whose results the ports branch on.
    pub(crate) fn oc851_machine(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        oc851_install_fakes();
        let mut r = machine(c, seed, salt, calls);
        c.bus.write32(OC851_CTRL, OC851_MAGIC);
        for addr in [
            0x0039_a768u32,
            0x0025_da90,
            0x0039_c778,
            0x0039_d860,
            0x0031_7670,
        ] {
            let v = r.next_u32() % 4;
            oc851_mail(c, addr, v);
        }
        r
    }

    /// The message-switch jump table at 0x45ff40 (index = message - 0xee).
    pub(crate) fn oc851_v31_table(c: &mut Cpu, msg: u32) {
        let mut t = [0x0019_4404u32; 0x26];
        for i in [0usize, 3, 10, 12, 36, 37] {
            t[i] = 0x0019_42e4;
        }
        t[0xfb - 0xee] = 0x0019_41fc;
        t[0xfc - 0xee] = 0x0019_4220;
        t[0xfd - 0xee] = 0x0019_42b8;
        t[0xfe - 0xee] = 0x0019_4364;
        t[0x10c - 0xee] = 0x0019_42f4;
        // A table entry outside the function: the `jump_out` exit.
        t[0x105 - 0xee] = 0x0040_0000;
        let _ = msg;
        for (i, v) in t.iter().enumerate() {
            c.bus.write32(0x0045_ff40 + 4 * i as u32, *v);
        }
    }

    /// `cFEStateBraggingRights_v31`: every message of the switch, the default
    /// (net state handler), out-of-range messages and a table entry outside
    /// the function. Not covered: a table entry equal to the function start
    /// (a restart that never ends in the test machine).
    #[test]
    fn bragging_rights_v31_matches() {
        const MSGS: [u32; 20] = [
            251, 252, 252, 252, 253, 254, 254, 268, 268, 238, 241, 248, 250, 274, 275, 0x100, 0x50,
            0x2000, 0x105, 252,
        ];
        check_lohi(
            ee::s02::f_001941b0__generated,
            bragging_rights_v31,
            400,
            &|c, seed| {
                let mut r = oc851_machine(c, seed, 0x1941b0, 3);
                let msg = MSGS[seed as usize % MSGS.len()];
                oc851_v31_table(c, msg);
                c.bus.write32(GAME_GP - 0xc8, DATA + 0x1_0000);
                c.bus.write32(OC851_SELF + 0x10, OC851_IFACE);
                c.bus.write32(OC851_SELF + 0x40, DATA + 0x2_0000);
                c.bus.write32(OC851_SELF + 0x738, OC851_MAP);
                for p in 0..2u32 {
                    let menu = OC851_SELF + 0x6d0 + p * OC851_MENU_STRIDE;
                    c.bus.write32(menu, DATA + 0x3_0000 + p * 0x100);
                    for k in 0..8u32 {
                        c.bus
                            .write32(menu + 8 + 4 * k, OC851_LISTBOX + (p * 8 + k) * 0x100);
                    }
                }
                for k in 0..16u32 {
                    let b = if r.next_u32() % 3 == 0 {
                        0xff
                    } else {
                        (k % 8) as u8
                    };
                    c.bus.write8(OC851_MAP + k, b);
                }
                let panel = r.next_u32() % 2;
                c.bus.write32(OC851_OBJ2 + 8, panel);
                c.bus.write32(OC851_OBJ2 + 0xc, r.next_u32() % 9);
                c.bus.write32(OC851_OBJ2 + 0x10, r.next_u32());
                c.g[A0][0] = sx(OC851_SELF);
                c.g[A1][0] = sx(msg);
                c.g[A2][0] = sx(OC851_OBJ2);
                c.pc = 0x0019_41b0;
            },
        );
    }
}
