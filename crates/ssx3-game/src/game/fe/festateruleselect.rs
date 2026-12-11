//! `src/fe/festateruleselect.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::tail_wrapper;
use crate::call::Callee;

use crate::call::Target;

use crate::events::back_edge_unwinds;
use crate::events::deliver_event_here;
use crate::events::event_due;

use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x0019_13b8,
        rule_select_fill_rule_list,
        "cFEStateRuleSelect_FillRuleList",
    ),
    (
        0x0019_1c48,
        fe_state_rule_select_on_activate,
        "cFEStateRuleSelect_OnActivate",
    ),
    (
        0x0019_27b0,
        cfe_state_bragging_rights_update_row_colors,
        "cFEStateBraggingRights_UpdateRowColors",
    ),
];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Small leaves.

// ---------------------------------------------------------------------------
// Front-end states.

// ---------------------------------------------------------------------------
// Widget actions.

/// `cUITemplate_MAP` fields of `event_select_update_confirm_popup`.
pub(crate) const POPUP_ACTIVE: u32 = 0x2cc;

/// `void cFEStateRuleSelect_FillRuleList(self, signed char first)`
/// (0x001913b8): fills the ten rule rows (listbox `0..9` and label `0t..9t`,
/// then `a`) from the game-rule mapping: label text, list entries by rule kind
/// (jump table at 0x45faf0: off/on, no/yes, percent, seconds, ... ), the
/// current value; then the arrow widgets and the menu frame (normal or
/// greyed out) and the row visibility.
pub fn rule_select_fill_rule_list(c: &mut Cpu) {
    if c.pc != 0x001913b8 {
        return rule_select_fill_rule_list_resume(c);
    }
    guest(c, |c| {
        c.cycles += 34;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xf0));
        c.g[V0][0] = 0x4a0000;
        c.sq(19, (c.g[SP][0] as u32).wrapping_add(0xb0));
        c.g[A1][0] = sx((c.g[A1][0] as u32) << 24);
        c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x90));
        c.g[V1][0] = 0x4a0000;
        c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.g[S3][0] = c.g[A0][0];
        c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.g[S5][0] = 0u64;
        c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.g[S7][0] = sx(((c.g[A1][0] as u32) as i32 >> 24) as u32);
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0xe0));
        c.g[S6][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0xd0));
        c.g[FP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
        c.sq(18, (c.g[SP][0] as u32).wrapping_add(0xc0));
        c.sq(20, (c.g[SP][0] as u32).wrapping_add(0xa0));
        c.sd((c.g[SP][0] as u32).wrapping_add(0x50), c.g[RA][0]);
        c.g[T1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x16a8));
        c.g[A2][0] = c.lb(c.g[T1][0] as u32);
        c.g[A3][0] = c.lb((c.g[T1][0] as u32).wrapping_add(0x1));
        c.g[T0][0] = c.lb((c.g[T1][0] as u32).wrapping_add(0x2));
        c.sb(c.g[SP][0] as u32, c.g[A2][0]);
        c.sb((c.g[SP][0] as u32).wrapping_add(0x1), c.g[A3][0]);
        c.sb((c.g[SP][0] as u32).wrapping_add(0x2), c.g[T0][0]);
        c.g[A3][0] = sx((c.g[V1][0] as u32).wrapping_add(0x16b0));
        c.g[V0][0] = c.lb(c.g[A3][0] as u32);
        c.g[A1][0] = c.lb((c.g[A3][0] as u32).wrapping_add(0x1));
        c.g[A2][0] = c.lb((c.g[A3][0] as u32).wrapping_add(0x2));
        c.sb((c.g[SP][0] as u32).wrapping_add(0x10), c.g[V0][0]);
        c.sb((c.g[SP][0] as u32).wrapping_add(0x11), c.g[A1][0]);
        c.sb((c.g[SP][0] as u32).wrapping_add(0x12), c.g[A2][0]);
        'l_191440: loop {
            'b_1917f0: {
                'b_1917ac: {
                    'b_1917a8: {
                        c.cycles += 13;
                        c.g[RA][0] = sx(0x00191448);
                        c.g[A0][0] = c.g[SP][0];
                        call_ptr(c, 0x00317670, 0x00191448)?;
                        c.g[A0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x40));
                        c.g[RA][0] = sx(0x00191454);
                        c.g[A1][0] = c.g[V0][0];
                        call_ptr(c, 0x0039d860, 0x00191454)?;
                        c.g[A0][0] = c.g[S6][0];
                        c.g[RA][0] = sx(0x00191460);
                        c.g[S0][0] = c.g[V0][0];
                        call_ptr(c, 0x00317670, 0x00191460)?;
                        c.g[A0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x40));
                        c.g[RA][0] = sx(0x0019146c);
                        c.g[A1][0] = c.g[V0][0];
                        call_ptr(c, 0x0039d860, 0x0019146c)?;
                        let t = c.g[S0][0] == 0u64;
                        c.g[S2][0] = c.g[V0][0];
                        if t {
                            break 'b_1917a8;
                        } else {
                            c.cycles += 2;
                            let t = c.g[S2][0] == 0u64;
                            c.g[V0][0] = sx((c.g[S5][0] as u32).wrapping_add(c.g[S7][0] as u32));
                            if t {
                                break 'b_1917a8;
                            } else {
                                c.cycles += 6;
                                c.g[V1][0] = c.lb((c.g[S3][0] as u32).wrapping_add(0x50));
                                c.g[V0][0] = sx((c.g[V0][0] as u32) << 24);
                                c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 24) as u32);
                                c.g[V1][0] = ((c.g[V0][0] as i64) < (c.g[V1][0] as i64)) as u64;
                                let t = c.g[V1][0] == 0u64;
                                c.g[A1][0] = 0x440000;
                                if t {
                                    break 'b_1917f0;
                                } else {
                                    'b_19175c: {
                                        c.cycles += 20;
                                        c.g[A0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x48));
                                        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1018));
                                        c.g[V1][0] = 0x440000;
                                        c.g[A0][0] =
                                            sx((c.g[A0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1008));
                                        c.g[S4][0] = c.lb(c.g[A0][0] as u32);
                                        c.g[V0][0] = sx((c.g[S4][0] as u32) << 2);
                                        c.g[V1][0] =
                                            sx((c.g[S4][0] as u32).wrapping_add(c.g[V1][0] as u32));
                                        c.g[V0][0] =
                                            sx((c.g[V0][0] as u32).wrapping_add(c.g[A1][0] as u32));
                                        c.g[S1][0] = c.lb(c.g[V1][0] as u32);
                                        c.g[RA][0] = sx(0x001914c4);
                                        c.g[A0][0] = c.lw(c.g[V0][0] as u32);
                                        call_ptr(c, 0x00317670, 0x001914c4)?;
                                        c.g[A1][0] = c.g[V0][0];
                                        c.g[RA][0] = sx(0x001914d0);
                                        c.g[A0][0] = c.g[S2][0];
                                        call_ptr(c, 0x003a1000, 0x001914d0)?;
                                        c.g[RA][0] = sx(0x001914d8);
                                        c.g[A0][0] = c.g[S0][0];
                                        call_ptr(c, 0x0039a670, 0x001914d8)?;
                                        c.g[V0][0] = (c.g[S1][0] < 0x7u64) as u64;
                                        let t = c.g[V0][0] == 0u64;
                                        c.sw((c.g[S0][0] as u32).wrapping_add(0x18), c.g[S4][0]);
                                        if t {
                                            break 'b_19175c;
                                        } else {
                                            'b_191708: {
                                                'b_191688: {
                                                    'b_1915e0: {
                                                        'b_19156c: {
                                                            'b_19154c: {
                                                                'b_191528: {
                                                                    c.cycles += 7;
                                                                    c.g[V0][0] = 0x460000;
                                                                    c.g[V1][0] = sx((c.g[S1][0]
                                                                        as u32)
                                                                        << 2);
                                                                    c.g[V0][0] = sx((c.g[V0][0]
                                                                        as u32)
                                                                        .wrapping_sub(0x510));
                                                                    c.g[V1][0] = sx((c.g[V1][0]
                                                                        as u32)
                                                                        .wrapping_add(
                                                                            c.g[V0][0] as u32,
                                                                        ));
                                                                    c.g[A0][0] =
                                                                        c.lw(c.g[V1][0] as u32);
                                                                    let t = c.g[A0][0] as u32;
                                                                    match t {
                                                                        0x00191500 => {
                                                                            c.cycles += 10;
                                                                            c.g[A0][0] = 0x460000;
                                                                            c.g[RA][0] =
                                                                                sx(0x0019150c);
                                                                            c.g[A0][0] =
                                                                                sx((c.g[A0][0]
                                                                                    as u32)
                                                                                    .wrapping_sub(
                                                                                        0x20c0,
                                                                                    ));
                                                                            call_ptr(
                                                                                c, 0x00317670,
                                                                                0x0019150c,
                                                                            )?;
                                                                            c.g[A1][0] = c.g[V0][0];
                                                                            c.g[A2][0] = 0u64;
                                                                            c.g[RA][0] =
                                                                                sx(0x0019151c);
                                                                            c.g[A0][0] = c.g[S0][0];
                                                                            call_ptr(
                                                                                c, 0x0039a568,
                                                                                0x0019151c,
                                                                            )?;
                                                                            c.g[A0][0] = 0x460000;
                                                                            let t = true;
                                                                            c.g[A0][0] =
                                                                                sx((c.g[A0][0]
                                                                                    as u32)
                                                                                    .wrapping_sub(
                                                                                        0x1fd8,
                                                                                    ));
                                                                            if t {
                                                                                break 'b_19154c;
                                                                            } else {
                                                                                break 'b_191528;
                                                                            }
                                                                        }
                                                                        0x00191528 => {
                                                                            break 'b_191528;
                                                                        }
                                                                        0x0019156c => {
                                                                            break 'b_19156c;
                                                                        }
                                                                        0x001915e0 => {
                                                                            break 'b_1915e0;
                                                                        }
                                                                        0x00191688 => {
                                                                            break 'b_191688;
                                                                        }
                                                                        0x00191708 => {
                                                                            break 'b_191708;
                                                                        }
                                                                        0x0019175c => {
                                                                            break 'b_19175c;
                                                                        }
                                                                        _ => {
                                                                            c.jump_out(
                                                                                t, 0x001913b8,
                                                                                0x00191938,
                                                                            );
                                                                            return Ok(());
                                                                        }
                                                                    }
                                                                }
                                                                c.cycles += 9;
                                                                c.g[A0][0] = 0x460000;
                                                                c.g[RA][0] = sx(0x00191534);
                                                                c.g[A0][0] = sx((c.g[A0][0]
                                                                    as u32)
                                                                    .wrapping_sub(0x580));
                                                                call_ptr(
                                                                    c, 0x00317670, 0x00191534,
                                                                )?;
                                                                c.g[A1][0] = c.g[V0][0];
                                                                c.g[A2][0] = 0u64;
                                                                c.g[RA][0] = sx(0x00191544);
                                                                c.g[A0][0] = c.g[S0][0];
                                                                call_ptr(
                                                                    c, 0x0039a568, 0x00191544,
                                                                )?;
                                                                c.g[A0][0] = 0x460000;
                                                                c.g[A0][0] = sx((c.g[A0][0]
                                                                    as u32)
                                                                    .wrapping_sub(0x2338));
                                                                break 'b_19154c;
                                                            }
                                                            c.cycles += 8;
                                                            c.g[RA][0] = sx(0x00191554);
                                                            call_ptr(c, 0x00317670, 0x00191554)?;
                                                            c.g[A1][0] = c.g[V0][0];
                                                            c.g[A0][0] = c.g[S0][0];
                                                            c.g[RA][0] = sx(0x00191564);
                                                            c.g[A2][0] = 0x1;
                                                            call_ptr(c, 0x0039a568, 0x00191564)?;
                                                            let t = true;

                                                            if t {
                                                                break 'b_19175c;
                                                            } else {
                                                                break 'b_19156c;
                                                            }
                                                        }
                                                        c.cycles += 29;
                                                        c.g[A0][0] = 0x460000;
                                                        c.g[RA][0] = sx(0x00191578);
                                                        c.g[A0][0] = sx((c.g[A0][0] as u32)
                                                            .wrapping_sub(0x20c0));
                                                        call_ptr(c, 0x00317670, 0x00191578)?;
                                                        c.g[A1][0] = c.g[V0][0];
                                                        c.g[A0][0] = c.g[S0][0];
                                                        c.g[RA][0] = sx(0x00191588);
                                                        c.g[A2][0] = 0u64;
                                                        call_ptr(c, 0x0039a568, 0x00191588)?;
                                                        c.g[A1][0] = 0x4a0000;
                                                        c.g[A0][0] = c.g[S0][0];
                                                        c.g[A1][0] = sx((c.g[A1][0] as u32)
                                                            .wrapping_add(0x16b8));
                                                        c.g[RA][0] = sx(0x0019159c);
                                                        c.g[A2][0] = 0x5a;
                                                        call_ptr(c, 0x0039a3f8, 0x0019159c)?;
                                                        c.g[A1][0] = 0x4a0000;
                                                        c.g[A0][0] = c.g[S0][0];
                                                        c.g[A1][0] = sx((c.g[A1][0] as u32)
                                                            .wrapping_add(0x16c0));
                                                        c.g[RA][0] = sx(0x001915b0);
                                                        c.g[A2][0] = 0x50;
                                                        call_ptr(c, 0x0039a3f8, 0x001915b0)?;
                                                        c.g[A1][0] = 0x4a0000;
                                                        c.g[A0][0] = c.g[S0][0];
                                                        c.g[A1][0] = sx((c.g[A1][0] as u32)
                                                            .wrapping_add(0x16c8));
                                                        c.g[RA][0] = sx(0x001915c4);
                                                        c.g[A2][0] = 0x46;
                                                        call_ptr(c, 0x0039a3f8, 0x001915c4)?;
                                                        c.g[A1][0] = 0x4a0000;
                                                        c.g[A0][0] = c.g[S0][0];
                                                        c.g[A1][0] = sx((c.g[A1][0] as u32)
                                                            .wrapping_add(0x16d0));
                                                        c.g[RA][0] = sx(0x001915d8);
                                                        c.g[A2][0] = 0x3c;
                                                        call_ptr(c, 0x0039a3f8, 0x001915d8)?;
                                                        let t = true;

                                                        if t {
                                                            break 'b_19175c;
                                                        } else {
                                                            break 'b_1915e0;
                                                        }
                                                    }
                                                    c.cycles += 42;
                                                    c.g[A1][0] = 0x4a0000;
                                                    c.g[A0][0] = c.g[S0][0];
                                                    c.g[A1][0] =
                                                        sx((c.g[A1][0] as u32)
                                                            .wrapping_add(0x16d8));
                                                    c.g[RA][0] = sx(0x001915f4);
                                                    c.g[A2][0] = 0xa;
                                                    call_ptr(c, 0x0039a3f8, 0x001915f4)?;
                                                    c.g[A1][0] = 0x4a0000;
                                                    c.g[A0][0] = c.g[S0][0];
                                                    c.g[A1][0] =
                                                        sx((c.g[A1][0] as u32)
                                                            .wrapping_add(0x16e0));
                                                    c.g[RA][0] = sx(0x00191608);
                                                    c.g[A2][0] = 0x5;
                                                    call_ptr(c, 0x0039a3f8, 0x00191608)?;
                                                    c.g[A1][0] = 0x4a0000;
                                                    c.g[A2][0] = 0x3;
                                                    c.g[A1][0] =
                                                        sx((c.g[A1][0] as u32)
                                                            .wrapping_add(0x16e8));
                                                    c.g[RA][0] = sx(0x0019161c);
                                                    c.g[A0][0] = c.g[S0][0];
                                                    call_ptr(c, 0x0039a3f8, 0x0019161c)?;
                                                    c.g[A0][0] = 0x460000;
                                                    c.g[RA][0] = sx(0x00191628);
                                                    c.g[A0][0] =
                                                        sx((c.g[A0][0] as u32)
                                                            .wrapping_sub(0x20c0));
                                                    call_ptr(c, 0x00317670, 0x00191628)?;
                                                    c.g[A1][0] = c.g[V0][0];
                                                    c.g[A0][0] = c.g[S0][0];
                                                    c.g[RA][0] = sx(0x00191638);
                                                    c.g[A2][0] = 0u64;
                                                    call_ptr(c, 0x0039a568, 0x00191638)?;
                                                    c.g[A1][0] = 0x4a0000;
                                                    c.g[A2][0] = 0xffffffffffff0000;
                                                    c.g[A1][0] =
                                                        sx((c.g[A1][0] as u32)
                                                            .wrapping_add(0x16f0));
                                                    c.g[A0][0] = c.g[S0][0];
                                                    c.g[RA][0] = sx(0x00191650);
                                                    c.g[A2][0] = c.g[A2][0] | 0xfffd;
                                                    call_ptr(c, 0x0039a3f8, 0x00191650)?;
                                                    c.g[A1][0] = 0x4a0000;
                                                    c.g[A2][0] = 0xffffffffffff0000;
                                                    c.g[A1][0] =
                                                        sx((c.g[A1][0] as u32)
                                                            .wrapping_add(0x16f8));
                                                    c.g[A0][0] = c.g[S0][0];
                                                    c.g[RA][0] = sx(0x00191668);
                                                    c.g[A2][0] = c.g[A2][0] | 0xfffb;
                                                    call_ptr(c, 0x0039a3f8, 0x00191668)?;
                                                    c.g[A1][0] = 0x4a0000;
                                                    c.g[A2][0] = 0xffffffffffff0000;
                                                    c.g[A1][0] =
                                                        sx((c.g[A1][0] as u32)
                                                            .wrapping_add(0x1700));
                                                    c.g[A0][0] = c.g[S0][0];
                                                    c.g[RA][0] = sx(0x00191680);
                                                    c.g[A2][0] = c.g[A2][0] | 0xfff6;
                                                    call_ptr(c, 0x0039a3f8, 0x00191680)?;
                                                    let t = true;

                                                    if t {
                                                        break 'b_19175c;
                                                    } else {
                                                        break 'b_191688;
                                                    }
                                                }
                                                c.cycles += 32;
                                                c.g[A1][0] = 0x4a0000;
                                                c.g[A0][0] = c.g[S0][0];
                                                c.g[A1][0] =
                                                    sx((c.g[A1][0] as u32).wrapping_add(0x13a0));
                                                c.g[RA][0] = sx(0x0019169c);
                                                c.g[A2][0] = 0u64;
                                                call_ptr(c, 0x0039a3f8, 0x0019169c)?;
                                                c.g[A1][0] = 0x4a0000;
                                                c.g[A0][0] = c.g[S0][0];
                                                c.g[A1][0] =
                                                    sx((c.g[A1][0] as u32).wrapping_add(0x14f8));
                                                c.g[RA][0] = sx(0x001916b0);
                                                c.g[A2][0] = 0u64;
                                                call_ptr(c, 0x0039a3f8, 0x001916b0)?;
                                                c.g[A1][0] = 0x4a0000;
                                                c.g[A0][0] = c.g[S0][0];
                                                c.g[A1][0] =
                                                    sx((c.g[A1][0] as u32).wrapping_add(0x1500));
                                                c.g[RA][0] = sx(0x001916c4);
                                                c.g[A2][0] = 0u64;
                                                call_ptr(c, 0x0039a3f8, 0x001916c4)?;
                                                c.g[A1][0] = 0x4a0000;
                                                c.g[A0][0] = c.g[S0][0];
                                                c.g[A1][0] =
                                                    sx((c.g[A1][0] as u32).wrapping_add(0x1508));
                                                c.g[RA][0] = sx(0x001916d8);
                                                c.g[A2][0] = 0u64;
                                                call_ptr(c, 0x0039a3f8, 0x001916d8)?;
                                                c.g[A1][0] = 0x4a0000;
                                                c.g[A0][0] = c.g[S0][0];
                                                c.g[A1][0] =
                                                    sx((c.g[A1][0] as u32).wrapping_add(0x1510));
                                                c.g[RA][0] = sx(0x001916ec);
                                                c.g[A2][0] = 0u64;
                                                call_ptr(c, 0x0039a3f8, 0x001916ec)?;
                                                c.g[A1][0] = 0x4a0000;
                                                c.g[A0][0] = c.g[S0][0];
                                                c.g[A1][0] =
                                                    sx((c.g[A1][0] as u32).wrapping_add(0x1518));
                                                c.g[RA][0] = sx(0x00191700);
                                                c.g[A2][0] = 0u64;
                                                call_ptr(c, 0x0039a3f8, 0x00191700)?;
                                                let t = true;

                                                if t {
                                                    break 'b_19175c;
                                                } else {
                                                    break 'b_191708;
                                                }
                                            }
                                            c.cycles += 21;
                                            c.g[A0][0] = 0x460000;
                                            c.g[RA][0] = sx(0x00191714);
                                            c.g[A0][0] =
                                                sx((c.g[A0][0] as u32).wrapping_sub(0x570));
                                            call_ptr(c, 0x00317670, 0x00191714)?;
                                            c.g[A1][0] = c.g[V0][0];
                                            c.g[A2][0] = 0u64;
                                            c.g[RA][0] = sx(0x00191724);
                                            c.g[A0][0] = c.g[S0][0];
                                            call_ptr(c, 0x0039a568, 0x00191724)?;
                                            c.g[A0][0] = 0x460000;
                                            c.g[RA][0] = sx(0x00191730);
                                            c.g[A0][0] =
                                                sx((c.g[A0][0] as u32).wrapping_sub(0x558));
                                            call_ptr(c, 0x00317670, 0x00191730)?;
                                            c.g[A1][0] = c.g[V0][0];
                                            c.g[A2][0] = 0u64;
                                            c.g[RA][0] = sx(0x00191740);
                                            c.g[A0][0] = c.g[S0][0];
                                            call_ptr(c, 0x0039a568, 0x00191740)?;
                                            c.g[A0][0] = 0x460000;
                                            c.g[RA][0] = sx(0x0019174c);
                                            c.g[A0][0] =
                                                sx((c.g[A0][0] as u32).wrapping_sub(0x540));
                                            call_ptr(c, 0x00317670, 0x0019174c)?;
                                            c.g[A1][0] = c.g[V0][0];
                                            c.g[A0][0] = c.g[S0][0];
                                            c.g[RA][0] = sx(0x0019175c);
                                            c.g[A2][0] = 0u64;
                                            call_ptr(c, 0x0039a568, 0x0019175c)?;
                                            break 'b_19175c;
                                        }
                                    }
                                    'b_191790: {
                                        c.cycles += 2;
                                        let t = c.g[S4][0] == 0u64;
                                        c.g[A1][0] = c.g[S4][0];
                                        if t {
                                            break 'b_191790;
                                        } else {
                                            c.cycles += 11;
                                            c.g[RA][0] = sx(0x0019176c);
                                            c.g[A0][0] = c.g[S3][0];
                                            Callee {
                                                addr: 0x00192240,
                                                f: ee::s02::cFEStateRuleSelect_GetRuleValue,
                                            }
                                            .call(c, 0x0019176c)?;
                                            c.g[A1][0] = c.g[V0][0];
                                            c.g[A0][0] = c.g[S0][0];
                                            c.g[RA][0] = sx(0x0019177c);
                                            c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                                            call_ptr(c, 0x0039a768, 0x0019177c)?;
                                            c.g[A1][0] =
                                                c.lbu((c.g[SP][0] as u32).wrapping_add(0x20));
                                            c.g[RA][0] = sx(0x00191788);
                                            c.g[A0][0] = c.g[S0][0];
                                            call_ptr(c, 0x0039a7a8, 0x00191788)?;
                                            let t = true;
                                            c.g[V0][0] = ((c.g[S5][0] as i64) < 9i64) as u64;
                                            if t {
                                                break 'b_1917ac;
                                            } else {
                                                break 'b_191790;
                                            }
                                        }
                                    }
                                    c.cycles += 6;
                                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                                    c.g[A1][0] = 0u64;
                                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                                    let t = c.g[V1][0] as u32;
                                    c.g[RA][0] = sx(0x001917a8);
                                    c.g[A0][0] =
                                        sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                    call_ptr(c, t, 0x001917a8)?;
                                    break 'b_1917a8;
                                }
                            }
                        }
                    }
                    c.cycles += 1;
                    c.g[V0][0] = ((c.g[S5][0] as i64) < 9i64) as u64;
                    break 'b_1917ac;
                }
                'b_1917d8: {
                    'b_1917cc: {
                        c.cycles += 2;
                        let t = c.g[V0][0] == 0u64;
                        c.g[V0][0] = c.lbu(c.g[SP][0] as u32);
                        if t {
                            break 'b_1917cc;
                        } else {
                            c.cycles += 6;
                            c.g[V1][0] = c.lbu((c.g[SP][0] as u32).wrapping_add(0x10));
                            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
                            c.sb(c.g[SP][0] as u32, c.g[V0][0]);
                            let t = true;
                            c.sb((c.g[SP][0] as u32).wrapping_add(0x10), c.g[V1][0]);
                            if t {
                                break 'b_1917d8;
                            } else {
                                break 'b_1917cc;
                            }
                        }
                    }
                    c.cycles += 3;
                    c.g[V0][0] = sx((c.g[S5][0] as u32).wrapping_add(0x58));
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x10), c.g[V0][0]);
                    c.sb(c.g[SP][0] as u32, c.g[V0][0]);
                    break 'b_1917d8;
                }
                c.cycles += 6;
                c.g[V0][0] = sx((c.g[S5][0] as u32).wrapping_add(0x1));
                c.g[V0][0] = sx((c.g[V0][0] as u32) << 24);
                c.g[S5][0] = sx(((c.g[V0][0] as u32) as i32 >> 24) as u32);
                c.g[V1][0] = ((c.g[S5][0] as i64) < 11i64) as u64;
                let t = c.g[V1][0] != 0u64;

                if t {
                    if event_due(c) {
                        deliver_event_here(c, 0x00191440);
                    }
                    continue 'l_191440;
                } else {
                    break 'b_1917f0;
                }
            }
            'b_191814: {
                c.cycles += 9;
                c.g[A0][0] = 0x4a0000;
                c.g[S0][0] = 0xff;
                c.g[RA][0] = sx(0x00191800);
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1398));
                call_ptr(c, 0x00317670, 0x00191800)?;
                c.g[A0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x40));
                c.g[RA][0] = sx(0x0019180c);
                c.g[A1][0] = c.g[V0][0];
                call_ptr(c, 0x0039d860, 0x0019180c)?;
                if c.g[V0][0] != 0u64 {
                    c.g[S0][0] = c.lbu((c.g[V0][0] as u32).wrapping_add(0x95));
                    break 'b_191814;
                } else {
                    break 'b_191814;
                }
            }
            'b_1918d0: {
                'b_1918bc: {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x48));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S0][0] as u32));
                    c.g[V1][0] = c.lb(c.g[V0][0] as u32);
                    let t = c.g[V1][0] != 0u64;
                    c.g[V0][0] = 0x460000;
                    if t {
                        break 'b_1918bc;
                    } else {
                        'b_19187c: {
                            c.cycles += 15;
                            c.g[A0][0] = 0x460000;
                            c.g[RA][0] = sx(0x00191834);
                            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1d90));
                            call_ptr(c, 0x00317670, 0x00191834)?;
                            c.g[A0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x40));
                            c.g[RA][0] = sx(0x00191840);
                            c.g[A1][0] = c.g[V0][0];
                            call_ptr(c, 0x0039d860, 0x00191840)?;
                            c.g[A0][0] = 0x460000;
                            c.g[S0][0] = c.g[V0][0];
                            c.g[RA][0] = sx(0x00191850);
                            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1d80));
                            call_ptr(c, 0x00317670, 0x00191850)?;
                            c.g[A0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x40));
                            c.g[RA][0] = sx(0x0019185c);
                            c.g[A1][0] = c.g[V0][0];
                            call_ptr(c, 0x0039d860, 0x0019185c)?;
                            let t = c.g[S0][0] == 0u64;
                            c.g[S1][0] = c.g[V0][0];
                            if t {
                                break 'b_19187c;
                            } else {
                                c.cycles += 6;
                                c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                                c.g[A1][0] = 0u64;
                                c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                                let t = c.g[V1][0] as u32;
                                c.g[RA][0] = sx(0x0019187c);
                                c.g[A0][0] =
                                    sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                call_ptr(c, t, 0x0019187c)?;
                                break 'b_19187c;
                            }
                        }
                        'b_191898: {
                            c.cycles += 2;
                            let t = c.g[S1][0] == 0u64;
                            c.g[A1][0] = 0u64;
                            if t {
                                break 'b_191898;
                            } else {
                                c.cycles += 5;
                                c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                                c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                                let t = c.g[V1][0] as u32;
                                c.g[RA][0] = sx(0x00191898);
                                c.g[A0][0] =
                                    sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                call_ptr(c, t, 0x00191898)?;
                                break 'b_191898;
                            }
                        }
                        c.cycles += 9;
                        c.g[V0][0] = 0x4a0000;
                        c.g[V1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1708));
                        c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x1708));
                        c.g[A1][0] = c.lbu((c.g[V1][0] as u32).wrapping_add(0x6));
                        c.g[V0][0] = c.lhu((c.g[V1][0] as u32).wrapping_add(0x4));
                        c.sw((c.g[SP][0] as u32).wrapping_add(0x30), c.g[A0][0]);
                        c.sh((c.g[SP][0] as u32).wrapping_add(0x34), c.g[V0][0]);
                        let t = true;
                        c.sb((c.g[SP][0] as u32).wrapping_add(0x36), c.g[A1][0]);
                        if t {
                            break 'b_1918d0;
                        } else {
                            break 'b_1918bc;
                        }
                    }
                }
                c.cycles += 5;
                c.g[V1][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x528));
                c.g[A0][0] = c.ld((c.g[V0][0] as u32).wrapping_sub(0x528));
                c.g[A1][0] = c.lhu((c.g[V1][0] as u32).wrapping_add(0x8));
                c.sd((c.g[SP][0] as u32).wrapping_add(0x30), c.g[A0][0]);
                c.sh((c.g[SP][0] as u32).wrapping_add(0x38), c.g[A1][0]);
                break 'b_1918d0;
            }
            'b_191900: {
                c.cycles += 9;
                c.g[RA][0] = sx(0x001918d8);
                c.g[A0][0] = c.g[FP][0];
                call_ptr(c, 0x00317670, 0x001918d8)?;
                c.g[A0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x40));
                c.g[RA][0] = sx(0x001918e4);
                c.g[A1][0] = c.g[V0][0];
                call_ptr(c, 0x0039c778, 0x001918e4)?;
                c.g[A1][0] = c.g[V0][0];
                c.g[V0][0] = 0xffff;
                let t = c.g[A1][0] == c.g[V0][0];
                c.g[A1][0] = c.g[A1][0] & 0xffff;
                if t {
                    break 'b_191900;
                } else {
                    c.cycles += 3;
                    c.g[A0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x00191900);
                    c.g[A2][0] = 0x1;
                    call_ptr(c, 0x0039c870, 0x00191900)?;
                    break 'b_191900;
                }
            }
            c.cycles += 14;
            c.g[RA][0] = sx(0x00191908);
            c.g[A0][0] = c.g[S3][0];
            Callee {
                addr: 0x00192488,
                f: ee::s02::cFEStateRuleSelect_UpdateRowVisibility,
            }
            .call(c, 0x00191908)?;
            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xe0));
            c.lq(17, (c.g[SP][0] as u32).wrapping_add(0xd0));
            c.lq(18, (c.g[SP][0] as u32).wrapping_add(0xc0));
            c.lq(19, (c.g[SP][0] as u32).wrapping_add(0xb0));
            c.lq(20, (c.g[SP][0] as u32).wrapping_add(0xa0));
            c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x90));
            c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x80));
            c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x70));
            c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x60));
            c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x50));
            let t = c.g[RA][0] as u32;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xf0));
            c.pc = t;
            return Ok(());
        }
    });
}

/// Native resume of `rule_select_fill_rule_list` (converted from the `entries` body): any entry
/// other than 0x001913b8, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn rule_select_fill_rule_list_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x001913b8 => {
                    c.cycles += 34;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xf0));
                    c.g[V0][0] = 0x4a0000;
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0xb0));
                    c.g[A1][0] = sx((c.g[A1][0] as u32) << 24);
                    c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x90));
                    c.g[V1][0] = 0x4a0000;
                    c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.g[S3][0] = c.g[A0][0];
                    c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.g[S5][0] = 0u64;
                    c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.g[S7][0] = sx(((c.g[A1][0] as u32) as i32 >> 24) as u32);
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0xe0));
                    c.g[S6][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0xd0));
                    c.g[FP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0xc0));
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0xa0));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x50), c.g[RA][0]);
                    c.g[T1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x16a8));
                    c.g[A2][0] = c.lb(c.g[T1][0] as u32);
                    c.g[A3][0] = c.lb((c.g[T1][0] as u32).wrapping_add(0x1));
                    c.g[T0][0] = c.lb((c.g[T1][0] as u32).wrapping_add(0x2));
                    c.sb(c.g[SP][0] as u32, c.g[A2][0]);
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x1), c.g[A3][0]);
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x2), c.g[T0][0]);
                    c.g[A3][0] = sx((c.g[V1][0] as u32).wrapping_add(0x16b0));
                    c.g[V0][0] = c.lb(c.g[A3][0] as u32);
                    c.g[A1][0] = c.lb((c.g[A3][0] as u32).wrapping_add(0x1));
                    c.g[A2][0] = c.lb((c.g[A3][0] as u32).wrapping_add(0x2));
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x10), c.g[V0][0]);
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x11), c.g[A1][0]);
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x12), c.g[A2][0]);
                    pc = 0x00191440;
                    continue;
                }
                0x00191440 => {
                    c.cycles += 13;
                    c.g[RA][0] = sx(0x00191448);
                    c.g[A0][0] = c.g[SP][0];
                    call_ptr(c, 0x00317670, 0x00191448)?;
                    c.g[A0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x00191454);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x00191454)?;
                    c.g[A0][0] = c.g[S6][0];
                    c.g[RA][0] = sx(0x00191460);
                    c.g[S0][0] = c.g[V0][0];
                    call_ptr(c, 0x00317670, 0x00191460)?;
                    c.g[A0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x0019146c);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x0019146c)?;
                    let t = c.g[S0][0] == 0u64;
                    c.g[S2][0] = c.g[V0][0];
                    if t {
                        pc = 0x001917a8;
                        continue;
                    }
                    pc = 0x00191474;
                    continue;
                }
                0x00191474 => {
                    c.cycles += 2;
                    let t = c.g[S2][0] == 0u64;
                    c.g[V0][0] = sx((c.g[S5][0] as u32).wrapping_add(c.g[S7][0] as u32));
                    if t {
                        pc = 0x001917a8;
                        continue;
                    }
                    pc = 0x0019147c;
                    continue;
                }
                0x0019147c => {
                    c.cycles += 6;
                    c.g[V1][0] = c.lb((c.g[S3][0] as u32).wrapping_add(0x50));
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 24);
                    c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 24) as u32);
                    c.g[V1][0] = ((c.g[V0][0] as i64) < (c.g[V1][0] as i64)) as u64;
                    let t = c.g[V1][0] == 0u64;
                    c.g[A1][0] = 0x440000;
                    if t {
                        pc = 0x001917f0;
                        continue;
                    }
                    pc = 0x00191494;
                    continue;
                }
                0x00191494 => {
                    c.cycles += 20;
                    c.g[A0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x48));
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1018));
                    c.g[V1][0] = 0x440000;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1008));
                    c.g[S4][0] = c.lb(c.g[A0][0] as u32);
                    c.g[V0][0] = sx((c.g[S4][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A1][0] as u32));
                    c.g[S1][0] = c.lb(c.g[V1][0] as u32);
                    c.g[RA][0] = sx(0x001914c4);
                    c.g[A0][0] = c.lw(c.g[V0][0] as u32);
                    call_ptr(c, 0x00317670, 0x001914c4)?;
                    c.g[A1][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x001914d0);
                    c.g[A0][0] = c.g[S2][0];
                    call_ptr(c, 0x003a1000, 0x001914d0)?;
                    c.g[RA][0] = sx(0x001914d8);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x0039a670, 0x001914d8)?;
                    c.g[V0][0] = (c.g[S1][0] < 0x7u64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x18), c.g[S4][0]);
                    if t {
                        pc = 0x0019175c;
                        continue;
                    }
                    pc = 0x001914e4;
                    continue;
                }
                0x001914e4 => {
                    c.cycles += 7;
                    c.g[V0][0] = 0x460000;
                    c.g[V1][0] = sx((c.g[S1][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x510));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[A0][0] as u32;

                    pc = t;
                    continue;
                }
                0x00191500 => {
                    c.cycles += 10;
                    c.g[A0][0] = 0x460000;
                    c.g[RA][0] = sx(0x0019150c);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x20c0));
                    call_ptr(c, 0x00317670, 0x0019150c)?;
                    c.g[A1][0] = c.g[V0][0];
                    c.g[A2][0] = 0u64;
                    c.g[RA][0] = sx(0x0019151c);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x0039a568, 0x0019151c)?;
                    c.g[A0][0] = 0x460000;
                    let t = true;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1fd8));
                    if t {
                        pc = 0x0019154c;
                        continue;
                    }
                    pc = 0x00191528;
                    continue;
                }
                0x00191528 => {
                    c.cycles += 9;
                    c.g[A0][0] = 0x460000;
                    c.g[RA][0] = sx(0x00191534);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x580));
                    call_ptr(c, 0x00317670, 0x00191534)?;
                    c.g[A1][0] = c.g[V0][0];
                    c.g[A2][0] = 0u64;
                    c.g[RA][0] = sx(0x00191544);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x0039a568, 0x00191544)?;
                    c.g[A0][0] = 0x460000;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x2338));
                    pc = 0x0019154c;
                    continue;
                }
                0x0019154c => {
                    c.cycles += 8;
                    c.g[RA][0] = sx(0x00191554);
                    call_ptr(c, 0x00317670, 0x00191554)?;
                    c.g[A1][0] = c.g[V0][0];
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x00191564);
                    c.g[A2][0] = 0x1;
                    call_ptr(c, 0x0039a568, 0x00191564)?;
                    let t = true;

                    if t {
                        pc = 0x0019175c;
                        continue;
                    }
                    pc = 0x0019156c;
                    continue;
                }
                0x0019156c => {
                    c.cycles += 29;
                    c.g[A0][0] = 0x460000;
                    c.g[RA][0] = sx(0x00191578);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x20c0));
                    call_ptr(c, 0x00317670, 0x00191578)?;
                    c.g[A1][0] = c.g[V0][0];
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x00191588);
                    c.g[A2][0] = 0u64;
                    call_ptr(c, 0x0039a568, 0x00191588)?;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x16b8));
                    c.g[RA][0] = sx(0x0019159c);
                    c.g[A2][0] = 0x5a;
                    call_ptr(c, 0x0039a3f8, 0x0019159c)?;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x16c0));
                    c.g[RA][0] = sx(0x001915b0);
                    c.g[A2][0] = 0x50;
                    call_ptr(c, 0x0039a3f8, 0x001915b0)?;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x16c8));
                    c.g[RA][0] = sx(0x001915c4);
                    c.g[A2][0] = 0x46;
                    call_ptr(c, 0x0039a3f8, 0x001915c4)?;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x16d0));
                    c.g[RA][0] = sx(0x001915d8);
                    c.g[A2][0] = 0x3c;
                    call_ptr(c, 0x0039a3f8, 0x001915d8)?;
                    let t = true;

                    if t {
                        pc = 0x0019175c;
                        continue;
                    }
                    pc = 0x001915e0;
                    continue;
                }
                0x001915e0 => {
                    c.cycles += 42;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x16d8));
                    c.g[RA][0] = sx(0x001915f4);
                    c.g[A2][0] = 0xa;
                    call_ptr(c, 0x0039a3f8, 0x001915f4)?;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x16e0));
                    c.g[RA][0] = sx(0x00191608);
                    c.g[A2][0] = 0x5;
                    call_ptr(c, 0x0039a3f8, 0x00191608)?;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A2][0] = 0x3;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x16e8));
                    c.g[RA][0] = sx(0x0019161c);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x0039a3f8, 0x0019161c)?;
                    c.g[A0][0] = 0x460000;
                    c.g[RA][0] = sx(0x00191628);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x20c0));
                    call_ptr(c, 0x00317670, 0x00191628)?;
                    c.g[A1][0] = c.g[V0][0];
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x00191638);
                    c.g[A2][0] = 0u64;
                    call_ptr(c, 0x0039a568, 0x00191638)?;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A2][0] = 0xffffffffffff0000;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x16f0));
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x00191650);
                    c.g[A2][0] = c.g[A2][0] | 0xfffd;
                    call_ptr(c, 0x0039a3f8, 0x00191650)?;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A2][0] = 0xffffffffffff0000;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x16f8));
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x00191668);
                    c.g[A2][0] = c.g[A2][0] | 0xfffb;
                    call_ptr(c, 0x0039a3f8, 0x00191668)?;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A2][0] = 0xffffffffffff0000;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1700));
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x00191680);
                    c.g[A2][0] = c.g[A2][0] | 0xfff6;
                    call_ptr(c, 0x0039a3f8, 0x00191680)?;
                    let t = true;

                    if t {
                        pc = 0x0019175c;
                        continue;
                    }
                    pc = 0x00191688;
                    continue;
                }
                0x00191688 => {
                    c.cycles += 32;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x13a0));
                    c.g[RA][0] = sx(0x0019169c);
                    c.g[A2][0] = 0u64;
                    call_ptr(c, 0x0039a3f8, 0x0019169c)?;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x14f8));
                    c.g[RA][0] = sx(0x001916b0);
                    c.g[A2][0] = 0u64;
                    call_ptr(c, 0x0039a3f8, 0x001916b0)?;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1500));
                    c.g[RA][0] = sx(0x001916c4);
                    c.g[A2][0] = 0u64;
                    call_ptr(c, 0x0039a3f8, 0x001916c4)?;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1508));
                    c.g[RA][0] = sx(0x001916d8);
                    c.g[A2][0] = 0u64;
                    call_ptr(c, 0x0039a3f8, 0x001916d8)?;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1510));
                    c.g[RA][0] = sx(0x001916ec);
                    c.g[A2][0] = 0u64;
                    call_ptr(c, 0x0039a3f8, 0x001916ec)?;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1518));
                    c.g[RA][0] = sx(0x00191700);
                    c.g[A2][0] = 0u64;
                    call_ptr(c, 0x0039a3f8, 0x00191700)?;
                    let t = true;

                    if t {
                        pc = 0x0019175c;
                        continue;
                    }
                    pc = 0x00191708;
                    continue;
                }
                0x00191708 => {
                    c.cycles += 21;
                    c.g[A0][0] = 0x460000;
                    c.g[RA][0] = sx(0x00191714);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x570));
                    call_ptr(c, 0x00317670, 0x00191714)?;
                    c.g[A1][0] = c.g[V0][0];
                    c.g[A2][0] = 0u64;
                    c.g[RA][0] = sx(0x00191724);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x0039a568, 0x00191724)?;
                    c.g[A0][0] = 0x460000;
                    c.g[RA][0] = sx(0x00191730);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x558));
                    call_ptr(c, 0x00317670, 0x00191730)?;
                    c.g[A1][0] = c.g[V0][0];
                    c.g[A2][0] = 0u64;
                    c.g[RA][0] = sx(0x00191740);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x0039a568, 0x00191740)?;
                    c.g[A0][0] = 0x460000;
                    c.g[RA][0] = sx(0x0019174c);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x540));
                    call_ptr(c, 0x00317670, 0x0019174c)?;
                    c.g[A1][0] = c.g[V0][0];
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0019175c);
                    c.g[A2][0] = 0u64;
                    call_ptr(c, 0x0039a568, 0x0019175c)?;
                    pc = 0x0019175c;
                    continue;
                }
                0x0019175c => {
                    c.cycles += 2;
                    let t = c.g[S4][0] == 0u64;
                    c.g[A1][0] = c.g[S4][0];
                    if t {
                        pc = 0x00191790;
                        continue;
                    }
                    pc = 0x00191764;
                    continue;
                }
                0x00191764 => {
                    c.cycles += 11;
                    c.g[RA][0] = sx(0x0019176c);
                    c.g[A0][0] = c.g[S3][0];
                    Callee {
                        addr: 0x00192240,
                        f: ee::s02::cFEStateRuleSelect_GetRuleValue,
                    }
                    .call(c, 0x0019176c)?;
                    c.g[A1][0] = c.g[V0][0];
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0019177c);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                    call_ptr(c, 0x0039a768, 0x0019177c)?;
                    c.g[A1][0] = c.lbu((c.g[SP][0] as u32).wrapping_add(0x20));
                    c.g[RA][0] = sx(0x00191788);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x0039a7a8, 0x00191788)?;
                    let t = true;
                    c.g[V0][0] = ((c.g[S5][0] as i64) < 9i64) as u64;
                    if t {
                        pc = 0x001917ac;
                        continue;
                    }
                    pc = 0x00191790;
                    continue;
                }
                0x00191790 => {
                    c.cycles += 6;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                    c.g[A1][0] = 0u64;
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x001917a8);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001917a8)?;
                    pc = 0x001917a8;
                    continue;
                }
                0x001917a8 => {
                    c.cycles += 1;
                    c.g[V0][0] = ((c.g[S5][0] as i64) < 9i64) as u64;
                    pc = 0x001917ac;
                    continue;
                }
                0x001917ac => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = c.lbu(c.g[SP][0] as u32);
                    if t {
                        pc = 0x001917cc;
                        continue;
                    }
                    pc = 0x001917b4;
                    continue;
                }
                0x001917b4 => {
                    c.cycles += 6;
                    c.g[V1][0] = c.lbu((c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
                    c.sb(c.g[SP][0] as u32, c.g[V0][0]);
                    let t = true;
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x10), c.g[V1][0]);
                    if t {
                        pc = 0x001917d8;
                        continue;
                    }
                    pc = 0x001917cc;
                    continue;
                }
                0x001917cc => {
                    c.cycles += 3;
                    c.g[V0][0] = sx((c.g[S5][0] as u32).wrapping_add(0x58));
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x10), c.g[V0][0]);
                    c.sb(c.g[SP][0] as u32, c.g[V0][0]);
                    pc = 0x001917d8;
                    continue;
                }
                0x001917d8 => {
                    c.cycles += 6;
                    c.g[V0][0] = sx((c.g[S5][0] as u32).wrapping_add(0x1));
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 24);
                    c.g[S5][0] = sx(((c.g[V0][0] as u32) as i32 >> 24) as u32);
                    c.g[V1][0] = ((c.g[S5][0] as i64) < 11i64) as u64;
                    let t = c.g[V1][0] != 0u64;

                    if t {
                        if back_edge_unwinds(c, 0x00191440) {
                            return Ok(());
                        }
                        pc = 0x00191440;
                        continue;
                    }
                    pc = 0x001917f0;
                    continue;
                }
                0x001917f0 => {
                    c.cycles += 9;
                    c.g[A0][0] = 0x4a0000;
                    c.g[S0][0] = 0xff;
                    c.g[RA][0] = sx(0x00191800);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1398));
                    call_ptr(c, 0x00317670, 0x00191800)?;
                    c.g[A0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x0019180c);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x0019180c)?;

                    if c.g[V0][0] != 0u64 {
                        c.g[S0][0] = c.lbu((c.g[V0][0] as u32).wrapping_add(0x95));
                        pc = 0x00191814;
                        continue;
                    }
                    pc = 0x00191814;
                    continue;
                }
                0x00191814 => {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x48));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S0][0] as u32));
                    c.g[V1][0] = c.lb(c.g[V0][0] as u32);
                    let t = c.g[V1][0] != 0u64;
                    c.g[V0][0] = 0x460000;
                    if t {
                        pc = 0x001918bc;
                        continue;
                    }
                    pc = 0x00191828;
                    continue;
                }
                0x00191828 => {
                    c.cycles += 15;
                    c.g[A0][0] = 0x460000;
                    c.g[RA][0] = sx(0x00191834);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1d90));
                    call_ptr(c, 0x00317670, 0x00191834)?;
                    c.g[A0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x00191840);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x00191840)?;
                    c.g[A0][0] = 0x460000;
                    c.g[S0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x00191850);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1d80));
                    call_ptr(c, 0x00317670, 0x00191850)?;
                    c.g[A0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x0019185c);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x0019185c)?;
                    let t = c.g[S0][0] == 0u64;
                    c.g[S1][0] = c.g[V0][0];
                    if t {
                        pc = 0x0019187c;
                        continue;
                    }
                    pc = 0x00191864;
                    continue;
                }
                0x00191864 => {
                    c.cycles += 6;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                    c.g[A1][0] = 0u64;
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x0019187c);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x0019187c)?;
                    pc = 0x0019187c;
                    continue;
                }
                0x0019187c => {
                    c.cycles += 2;
                    let t = c.g[S1][0] == 0u64;
                    c.g[A1][0] = 0u64;
                    if t {
                        pc = 0x00191898;
                        continue;
                    }
                    pc = 0x00191884;
                    continue;
                }
                0x00191884 => {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x00191898);
                    c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x00191898)?;
                    pc = 0x00191898;
                    continue;
                }
                0x00191898 => {
                    c.cycles += 9;
                    c.g[V0][0] = 0x4a0000;
                    c.g[V1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1708));
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x1708));
                    c.g[A1][0] = c.lbu((c.g[V1][0] as u32).wrapping_add(0x6));
                    c.g[V0][0] = c.lhu((c.g[V1][0] as u32).wrapping_add(0x4));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x30), c.g[A0][0]);
                    c.sh((c.g[SP][0] as u32).wrapping_add(0x34), c.g[V0][0]);
                    let t = true;
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x36), c.g[A1][0]);
                    if t {
                        pc = 0x001918d0;
                        continue;
                    }
                    pc = 0x001918bc;
                    continue;
                }
                0x001918bc => {
                    c.cycles += 5;
                    c.g[V1][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x528));
                    c.g[A0][0] = c.ld((c.g[V0][0] as u32).wrapping_sub(0x528));
                    c.g[A1][0] = c.lhu((c.g[V1][0] as u32).wrapping_add(0x8));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x30), c.g[A0][0]);
                    c.sh((c.g[SP][0] as u32).wrapping_add(0x38), c.g[A1][0]);
                    pc = 0x001918d0;
                    continue;
                }
                0x001918d0 => {
                    c.cycles += 9;
                    c.g[RA][0] = sx(0x001918d8);
                    c.g[A0][0] = c.g[FP][0];
                    call_ptr(c, 0x00317670, 0x001918d8)?;
                    c.g[A0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x001918e4);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039c778, 0x001918e4)?;
                    c.g[A1][0] = c.g[V0][0];
                    c.g[V0][0] = 0xffff;
                    let t = c.g[A1][0] == c.g[V0][0];
                    c.g[A1][0] = c.g[A1][0] & 0xffff;
                    if t {
                        pc = 0x00191900;
                        continue;
                    }
                    pc = 0x001918f4;
                    continue;
                }
                0x001918f4 => {
                    c.cycles += 3;
                    c.g[A0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x00191900);
                    c.g[A2][0] = 0x1;
                    call_ptr(c, 0x0039c870, 0x00191900)?;
                    pc = 0x00191900;
                    continue;
                }
                0x00191900 => {
                    c.cycles += 14;
                    c.g[RA][0] = sx(0x00191908);
                    c.g[A0][0] = c.g[S3][0];
                    Callee {
                        addr: 0x00192488,
                        f: ee::s02::cFEStateRuleSelect_UpdateRowVisibility,
                    }
                    .call(c, 0x00191908)?;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xe0));
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0xd0));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0xc0));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0xb0));
                    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0xa0));
                    c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x90));
                    c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x50));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xf0));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x001913b8, 0x00191938);
                    return Ok(());
                }
            }
        }
    });
}

/// `cFEStateRuleSelect::OnActivate` (0x191c48): forwards to `UIState_OnActivate`
/// (0x39e4c0) through the function table, returning its result.
pub fn fe_state_rule_select_on_activate(c: &mut Cpu) {
    tail_wrapper(c, None, Target::Table(0x0039_e4c0), 0x0019_1c58);
}

/// `void cFEStateBraggingRights_UpdateRowColors(self)` (0x001927b0): colours the 8 player-row widgets (`+8..`): the selected row (index at `obj+0x95`) white, enabled rows by the list box (`UIListBox_GetSelectedValue`) one of two colour pairs, via the widget vtable colour method (+0x5c).
pub fn cfe_state_bragging_rights_update_row_colors(c: &mut Cpu) {
    guest(c, |c| {
        'b_1928e0: {
            c.cycles += 16;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x90));
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x30));
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
            c.g[S2][0] = c.g[A0][0];
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x40));
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x20));
            c.sd((c.g[SP][0] as u32).wrapping_add(0x10), c.g[RA][0]);
            c.swc1(25, (c.g[SP][0] as u32).wrapping_add(0x88));
            c.swc1(24, (c.g[SP][0] as u32).wrapping_add(0x80));
            c.swc1(23, (c.g[SP][0] as u32).wrapping_add(0x78));
            c.swc1(22, (c.g[SP][0] as u32).wrapping_add(0x70));
            c.swc1(21, (c.g[SP][0] as u32).wrapping_add(0x68));
            c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x60));
            c.g[V0][0] = c.lw(c.g[S2][0] as u32);
            let t = c.g[V0][0] == 0u64;
            c.g[S1][0] = 0u64;
            if t {
                break 'b_1928e0;
            } else {
                c.cycles += 10;
                c.g[S3][0] = c.lb((c.g[V0][0] as u32).wrapping_add(0x95));
                c.g[AT][0] = 0x3f800000;
                c.mtc1(1, 20);
                c.g[S0][0] = sx((c.g[S2][0] as u32).wrapping_add(0x8));
                c.lwc1(25, (c.g[GP][0] as u32).wrapping_sub(0x59cc));
                c.lwc1(24, (c.g[GP][0] as u32).wrapping_sub(0x59c8));
                c.lwc1(23, (c.g[GP][0] as u32).wrapping_sub(0x59c4));
                c.lwc1(22, (c.g[GP][0] as u32).wrapping_sub(0x59c0));
                c.lwc1(21, (c.g[GP][0] as u32).wrapping_sub(0x59bc));
                c.g[V0][0] = c.lw(c.g[S0][0] as u32);
                'l_192818: loop {
                    'b_1928d4: {
                        'b_1928d0: {
                            'b_1928cc: {
                                c.cycles += 2;
                                let t = c.g[V0][0] == 0u64;
                                c.g[A0][0] = c.g[S2][0];
                                if t {
                                    break 'b_1928cc;
                                } else {
                                    c.cycles += 4;
                                    c.g[RA][0] = sx(0x00192828);
                                    c.g[A1][0] = c.g[S1][0];
                                    Callee {
                                        addr: 0x00192948,
                                        f: ee::s02::cFEStateBraggingRights_IsRowEnabled,
                                    }
                                    .call(c, 0x00192828)?;
                                    if c.g[V0][0] == 0u64 {
                                        c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x1));
                                        break 'b_1928d0;
                                    } else {
                                        'b_1928a0: {
                                            'b_19288c: {
                                                'b_19285c: {
                                                    c.cycles += 2;
                                                    let t = c.g[S1][0] != c.g[S3][0];
                                                    c.g[A1][0] = c.g[SP][0];
                                                    if t {
                                                        break 'b_19285c;
                                                    } else {
                                                        c.cycles += 9;
                                                        c.g[V0][0] = c.lw(c.g[S0][0] as u32);
                                                        c.g[V1][0] = c
                                                            .lw((c.g[V0][0] as u32)
                                                                .wrapping_add(0x8));
                                                        c.g[A0][0] = c
                                                            .lh((c.g[V1][0] as u32)
                                                                .wrapping_add(0x58));
                                                        c.swc1(20, c.g[SP][0] as u32);
                                                        c.swc1(
                                                            20,
                                                            (c.g[SP][0] as u32).wrapping_add(0x4),
                                                        );
                                                        c.g[A0][0] = sx((c.g[V0][0] as u32)
                                                            .wrapping_add(c.g[A0][0] as u32));
                                                        c.swc1(
                                                            20,
                                                            (c.g[SP][0] as u32).wrapping_add(0x8),
                                                        );
                                                        let t = true;
                                                        c.swc1(
                                                            20,
                                                            (c.g[SP][0] as u32).wrapping_add(0xc),
                                                        );
                                                        if t {
                                                            break 'b_19288c;
                                                        } else {
                                                            break 'b_19285c;
                                                        }
                                                    }
                                                }
                                                c.cycles += 4;
                                                c.g[RA][0] = sx(0x00192864);
                                                c.g[A0][0] = c.lw(c.g[S0][0] as u32);
                                                call_ptr(c, 0x0039a738, 0x00192864)?;
                                                let t = c.g[V0][0] == 0u64;
                                                c.g[A1][0] = c.g[SP][0];
                                                if t {
                                                    break 'b_1928a0;
                                                } else {
                                                    c.cycles += 8;
                                                    c.g[V0][0] = c.lw(c.g[S0][0] as u32);
                                                    c.g[V1][0] =
                                                        c.lw((c.g[V0][0] as u32).wrapping_add(0x8));
                                                    c.g[A0][0] = c
                                                        .lh((c.g[V1][0] as u32).wrapping_add(0x58));
                                                    c.swc1(20, c.g[SP][0] as u32);
                                                    c.swc1(
                                                        25,
                                                        (c.g[SP][0] as u32).wrapping_add(0x4),
                                                    );
                                                    c.g[A0][0] = sx((c.g[V0][0] as u32)
                                                        .wrapping_add(c.g[A0][0] as u32));
                                                    c.swc1(
                                                        24,
                                                        (c.g[SP][0] as u32).wrapping_add(0x8),
                                                    );
                                                    c.sw(
                                                        (c.g[SP][0] as u32).wrapping_add(0xc),
                                                        0u64,
                                                    );
                                                    break 'b_19288c;
                                                }
                                            }
                                            c.cycles += 5;
                                            c.g[V0][0] =
                                                c.lw((c.g[V1][0] as u32).wrapping_add(0x5c));
                                            let t = c.g[V0][0] as u32;
                                            c.g[RA][0] = sx(0x00192898);
                                            c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x1));
                                            call_ptr(c, t, 0x00192898)?;
                                            let t = true;
                                            c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x4));
                                            if t {
                                                break 'b_1928d4;
                                            } else {
                                                break 'b_1928a0;
                                            }
                                        }
                                        c.cycles += 11;
                                        c.g[V0][0] = c.lw(c.g[S0][0] as u32);
                                        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8));
                                        c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x58));
                                        c.swc1(20, c.g[SP][0] as u32);
                                        c.swc1(23, (c.g[SP][0] as u32).wrapping_add(0x4));
                                        c.g[A0][0] =
                                            sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                        c.swc1(22, (c.g[SP][0] as u32).wrapping_add(0x8));
                                        c.swc1(21, (c.g[SP][0] as u32).wrapping_add(0xc));
                                        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x5c));
                                        let t = c.g[V0][0] as u32;
                                        c.g[RA][0] = sx(0x001928cc);
                                        c.g[A1][0] = c.g[SP][0];
                                        call_ptr(c, t, 0x001928cc)?;
                                        break 'b_1928cc;
                                    }
                                }
                            }
                            c.cycles += 1;
                            c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x1));
                            break 'b_1928d0;
                        }
                        c.cycles += 1;
                        c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x4));
                        break 'b_1928d4;
                    }
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[S1][0] as i64) < 8i64) as u64;
                    if c.g[V0][0] != 0u64 {
                        c.g[V0][0] = c.lw(c.g[S0][0] as u32);
                        if event_due(c) {
                            deliver_event_here(c, 0x00192818);
                        }
                        continue 'l_192818;
                    } else {
                        break 'b_1928e0;
                    }
                }
            }
        }
        c.cycles += 13;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x10));
        c.lwc1(25, (c.g[SP][0] as u32).wrapping_add(0x88));
        c.lwc1(24, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.lwc1(23, (c.g[SP][0] as u32).wrapping_add(0x78));
        c.lwc1(22, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.lwc1(21, (c.g[SP][0] as u32).wrapping_add(0x68));
        c.lwc1(20, (c.g[SP][0] as u32).wrapping_add(0x60));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
        c.pc = t;
        return Ok(());
    });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::fakes::machine;

    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    use ssx3_ee as ee;

    // -----------------------------------------------------------------------
    // 0x1926f0 cFEStateBraggingRights_InitPlayerRows.

    // -----------------------------------------------------------------------
    // 0x191c68 cFEStateRuleSelect_OnWidgetAction.

    use crate::difftest::fakes;

    pub(crate) use crate::game::ui::uimenu::tests::OC776_CTRL;
    pub(crate) use crate::game::ui::uimenu::tests::OC776_MAGIC;
    use std::sync::atomic::AtomicUsize;

    pub(crate) const OC776_THIS: u32 = DATA + 0x1_0000;

    pub(crate) const OC776_ROWS: u32 = DATA + 0x2_0000;

    pub(crate) const OC776_VT: u32 = DATA + 0x4_0000;

    pub(crate) static OC776_PREV_HASH: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC776_PREV_FIND: AtomicUsize = AtomicUsize::new(0);

    /// Gated fake of `StrHash` (0x317670): the hash is the first two
    /// characters of the name (logged like any fake call).
    pub(crate) fn oc776_fake_hash(c: &mut Cpu) {
        if c.bus.read32(OC776_CTRL) != OC776_MAGIC {
            return fakes::fall_back(c, &OC776_PREV_HASH, ee::s10::f_00317670__generated);
        }
        let ra = c.g[RA][0] as u32;
        let name = c.g[A0][0] as u32;
        let hash = c.bus.read8(name) as u32 | (c.bus.read8(name + 1) as u32) << 8;
        fakes::fake_call(c, 0x0031_7670);
        if c.pc == ra {
            c.g[V0][0] = hash as u64;
        }
    }

    /// Gated fake of `UIScreen_FindObject` (0x39d860): the object of a row
    /// name hash ("0b".."9b", "ab", "bb" and the "t" twins), or null when the
    /// fixture's absence mask (`CTRL + 4`) has its bit.
    pub(crate) fn oc776_fake_find(c: &mut Cpu) {
        if c.bus.read32(OC776_CTRL) != OC776_MAGIC {
            return fakes::fall_back(c, &OC776_PREV_FIND, ee::s13::f_0039d860__generated);
        }
        let ra = c.g[RA][0] as u32;
        let hash = c.g[A1][0] as u32;
        let mask = c.bus.read32(OC776_CTRL + 4);
        let closes_popup = c.bus.read32(OC776_CTRL + 8) != 0 && hash & 0xff == b'1' as u32;
        fakes::fake_call(c, 0x0039_d860);
        if c.pc == ra {
            if closes_popup {
                c.bus.write32(OC776_THIS + POPUP_ACTIVE, 0);
            }
            let (c0, c1) = (hash & 0xff, (hash >> 8) & 0xff);
            let row = if c0 < 0x40 {
                c0.wrapping_sub(0x30)
            } else {
                c0.wrapping_sub(0x61) + 9
            };
            let n = row.wrapping_mul(2).wrapping_add((c1 == b't' as u32) as u32);
            c.g[V0][0] = if n >= 32 || mask >> n & 1 != 0 {
                0
            } else {
                (OC776_ROWS + n * 0x200) as u64
            };
        }
    }

    pub(crate) fn oc776_install_fakes() {
        use std::ptr::addr_of_mut;
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317670),
            oc776_fake_hash,
            &OC776_PREV_HASH,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_0039D860),
            oc776_fake_find,
            &OC776_PREV_FIND,
        );
    }

    pub(crate) use crate::game::camera::trigger::cameratriggerfactory::tests::oc800_machine;
    pub(crate) use crate::game::camera::trigger::cameratriggerfactory::tests::oc800_mask;

    pub(crate) use crate::game::camera::trigger::cameratriggerfactory::tests::OC800_SELF;

    pub(crate) use crate::game::fe::festatecharselect::tests::OC800_ENG;

    use crate::game::main::loadscreens::tests::oc736_force;

    pub(crate) const OC800_MAP: u32 = DATA + 0x2e_1000;

    /// `cFEStateRuleSelect_FillRuleList`: `first` of 0 to 3 rows into a list
    /// of 0 to 13 rules of every kind (0 to 8), widgets present or missing
    /// (the `FindObject` fake answers by a per-seed bit mask), the frame
    /// lookup failing (0xffff) or not.
    #[test]
    fn rule_select_fill_rule_list_matches() {
        check(
            ee::s02::f_001913b8__generated,
            rule_select_fill_rule_list,
            300,
            &|c, seed| {
                let mut r = oc800_machine(c, seed, 0x0019_13b8, 200);
                // The kind jump table (kinds 0 to 6).
                for (i, t) in [
                    0x0019_175cu32,
                    0x0019_1500,
                    0x0019_1528,
                    0x0019_156c,
                    0x0019_15e0,
                    0x0019_1688,
                    0x0019_1708,
                ]
                .into_iter()
                .enumerate()
                {
                    c.bus.write32(0x0045_faf0 + 4 * i as u32, t);
                }
                // D_00441008 (kind per rule) and D_00441018 (label id per rule).
                for i in 0..0x10u32 {
                    c.bus.write8(0x0044_1008 + i, (r.next_u32() % 9) as u8);
                    c.bus.write32(0x0044_1018 + 4 * i, r.next_u32());
                }
                c.bus.write32(OC800_SELF + 0x40, OC800_ENG);
                c.bus.write32(OC800_SELF + 0x48, OC800_MAP);
                c.bus.write8(OC800_SELF + 0x50, ((seed / 3) % 14) as u8);
                for i in 0..0x20u32 {
                    let rule = if r.next_u32() % 4 == 0 {
                        0
                    } else {
                        r.next_u32() % 12
                    };
                    c.bus.write8(OC800_MAP + i, rule as u8);
                }
                let mask = match seed % 3 {
                    0 => 0xffff_ffff,
                    _ => r.next_u32() | r.next_u32() | 0x8000_0000,
                };
                oc800_mask(c, 0x0039_d860, mask);
                if seed % 2 == 0 {
                    oc736_force(c, 0x0039_c778, 0xffff);
                }
                c.g[A0][0] = sx(OC800_SELF);
                c.g[A1][0] = sx((seed / 42) % 4);
                c.pc = 0x0019_13b8;
            },
        );
    }

    /// The wrapper calls UIState_OnActivate through the table; a0 points at
    /// zeroed data (empty list), the callee runs for real.
    #[test]
    fn fe_state_rule_select_on_activate_matches() {
        check(
            ee::s02::f_00191c48__generated,
            fe_state_rule_select_on_activate,
            40,
            &|c, seed| {
                let mut r = machine(c, seed, 0x191c_48, 0);
                c.g[A0][0] = (DATA + 0x1000 + (r.next_u32() & 0xff0)) as u64;
                c.pc = 0x0019_1c48;
            },
        );
    }

    /// Gate word of this module's fakes (in the machine's own RAM).
    pub(crate) const OC847_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC847_MAGIC: u32 = 0x8470_f4ce;

    /// FindObject results, 2 bits per call (0: null, 1..3: widget object).
    pub(crate) const OC847_FIND_MASK: u32 = OC847_CTRL + 4;

    /// Number of FindObject calls so far.
    pub(crate) const OC847_FIND_N: u32 = OC847_CTRL + 8;

    /// Non-zero: UIScreen_LookupValue returns 0xffff.
    pub(crate) const OC847_LOOKUP_NONE: u32 = OC847_CTRL + 0xc;

    /// UIListBox_GetSelectedValue results, one bit per call.
    pub(crate) const OC847_SEL_MASK: u32 = OC847_CTRL + 0x10;

    pub(crate) const OC847_SEL_N: u32 = OC847_CTRL + 0x14;

    /// IsRowEnabled result bits by row.
    pub(crate) const OC847_ROW_MASK: u32 = OC847_CTRL + 0x18;

    /// Widget objects returned by the FindObject fake, and their vtable.
    pub(crate) const OC847_OBJS: u32 = DATA + 0x20_1000;

    pub(crate) const OC847_VT: u32 = DATA + 0x20_8000;

    pub(crate) fn oc847_post_none(_c: &mut Cpu, _a0: u32, _a1: u32) {}

    /// FindObject: null or one of three widget objects, per call by mask.
    pub(crate) fn oc847_post_find(c: &mut Cpu, _a0: u32, _a1: u32) {
        let n = c.bus.read32(OC847_FIND_N);
        c.bus.write32(OC847_FIND_N, n + 1);
        let sel = (c.bus.read32(OC847_FIND_MASK) >> (2 * (n % 16))) & 3;
        c.g[V0][0] = if sel == 0 {
            0
        } else {
            (OC847_OBJS + sel * 0x200) as u64
        };
    }

    pub(crate) fn oc847_post_lookup(c: &mut Cpu, _a0: u32, _a1: u32) {
        if c.bus.read32(OC847_LOOKUP_NONE) != 0 {
            c.g[V0][0] = 0xffff;
        }
    }

    pub(crate) fn oc847_post_selected(c: &mut Cpu, _a0: u32, _a1: u32) {
        let n = c.bus.read32(OC847_SEL_N);
        c.bus.write32(OC847_SEL_N, n + 1);
        c.g[V0][0] = ((c.bus.read32(OC847_SEL_MASK) >> (n % 32)) & 1) as u64;
    }

    pub(crate) fn oc847_post_row_enabled(c: &mut Cpu, _a0: u32, a1: u32) {
        c.g[V0][0] = ((c.bus.read32(OC847_ROW_MASK) >> (a1 % 32)) & 1) as u64;
    }

    macro_rules! oc847_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr, $post:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC847_CTRL) != OC847_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    let ra = c.g[RA][0] as u32;
                    let (a0, a1) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
                    fakes::fake_call(c, $addr);
                    if c.pc == ra {
                        $post(c, a0, a1);
                    }
                }
            )*
            pub(crate) fn oc847_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc847_fakes!(
        (
            oc847_fake_sprintf,
            OC847_PREV_SPRINTF,
            ee::s15::OVERRIDE_00417828,
            ee::s15::f_00417828__generated,
            0x0041_7828,
            oc847_post_none
        ),
        (
            oc847_fake_hash,
            OC847_PREV_HASH,
            ee::s10::OVERRIDE_00317670,
            ee::s10::f_00317670__generated,
            0x0031_7670,
            oc847_post_none
        ),
        (
            oc847_fake_find,
            OC847_PREV_FIND,
            ee::s13::OVERRIDE_0039D860,
            ee::s13::f_0039d860__generated,
            0x0039_d860,
            oc847_post_find
        ),
        (
            oc847_fake_set_text,
            OC847_PREV_SET_TEXT,
            ee::s13::OVERRIDE_003A1000,
            ee::s13::f_003a1000__generated,
            0x003a_1000,
            oc847_post_none
        ),
        (
            oc847_fake_selected,
            OC847_PREV_SELECTED,
            ee::s13::OVERRIDE_0039A738,
            ee::s13::f_0039a738__generated,
            0x0039_a738,
            oc847_post_selected
        ),
        (
            oc847_fake_lookup,
            OC847_PREV_LOOKUP,
            ee::s13::OVERRIDE_0039C778,
            ee::s13::f_0039c778__generated,
            0x0039_c778,
            oc847_post_lookup
        ),
        (
            oc847_fake_start,
            OC847_PREV_START,
            ee::s13::OVERRIDE_0039C870,
            ee::s13::f_0039c870__generated,
            0x0039_c870,
            oc847_post_none
        ),
        (
            oc847_fake_row_enabled,
            OC847_PREV_ROW_ENABLED,
            ee::s02::OVERRIDE_00192948,
            ee::s02::f_00192948__generated,
            0x0019_2948,
            oc847_post_row_enabled
        ),
        (
            oc847_fake_visibility,
            OC847_PREV_VISIBILITY,
            ee::s02::OVERRIDE_00192488,
            ee::s02::f_00192488__generated,
            0x0019_2488,
            oc847_post_none
        ),
        (
            oc847_fake_fill_list,
            OC847_PREV_FILL_LIST,
            ee::s02::OVERRIDE_001913B8,
            ee::s02::f_001913b8__generated,
            0x0019_13b8,
            oc847_post_none
        ),
    );

    /// Arms the gated fakes and sets this fixture's control words.
    pub(crate) fn oc847_arm(c: &mut Cpu, r: &mut crate::difftest::Rng, seed: u32) {
        oc847_install_fakes();
        c.bus.write32(OC847_CTRL, OC847_MAGIC);
        // Mostly "found", some nulls; every 5th seed finds everything.
        let find = if seed % 5 == 0 {
            0x5555_5555 | r.next_u32() & 0xaaaa_aaaa
        } else {
            r.next_u32()
        };
        c.bus.write32(OC847_FIND_MASK, find);
        c.bus.write32(OC847_LOOKUP_NONE, seed & 1);
        c.bus.write32(OC847_SEL_MASK, r.next_u32());
        c.bus.write32(OC847_ROW_MASK, r.next_u32());
        // Widget objects: vtable with the colour/text method (+0x48 delta,
        // +0x4c function) and the row colour method (+0x58, +0x5c).
        for k in 1..4u32 {
            let obj = OC847_OBJS + k * 0x200;
            c.bus.write32(obj + 8, OC847_VT);
        }
        for off in [0x48u32, 0x58] {
            let delta = r.next_u32() as i16 as i32 & !3;
            c.bus.write16(OC847_VT + off, delta as u16);
            c.bus.write32(OC847_VT + off + 4, fakes::FAKE + 0x10 + off);
        }
    }

    /// `UpdateRowColors`: eight rows with missing or present widgets, the
    /// selected row, enabled or disabled rows and the list box answers.
    #[test]
    fn cfe_state_bragging_rights_update_row_colors_matches() {
        check(
            ee::s02::f_001927b0__generated,
            cfe_state_bragging_rights_update_row_colors,
            400,
            &|c, seed| {
                let mut r = machine(c, seed, 0x8476, 24);
                oc847_arm(c, &mut r, seed);
                let this = DATA + 0x1000;
                let owner = DATA + 0x2000;
                c.bus.write32(this, if seed % 17 == 3 { 0 } else { owner });
                c.bus.write8(owner + 0x95, (r.next_u32() % 9) as u8);
                for i in 0..8u32 {
                    let w = if r.next_u32() % 5 == 0 {
                        0
                    } else {
                        OC847_OBJS + (1 + i % 3) * 0x200
                    };
                    c.bus.write32(this + 8 + 4 * i, w);
                }
                for off in [0x59ccu32, 0x59c8, 0x59c4, 0x59c0, 0x59bc] {
                    c.bus.write32(GAME_GP - off, r.edge_f32());
                }
                c.g[A0][0] = this as u64;
            },
        );
    }
}
