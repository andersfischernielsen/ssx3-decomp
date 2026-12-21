//! `src/ui/uiscreen.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;

use crate::call::Flow;
use crate::call::Frame;

use crate::call::VSlot;

use crate::events::deliver_event_here;
use crate::events::event_due;

pub(crate) use crate::game::fe::feasyncfile::lw_5 as lw_2;

use crate::guest::Addr;

use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (0x0039_da20, cuiscroll_set_range, "cUIScroll_SetRange"),
    (0x0039_e130, c_ui_slider_render, "cUISlider_Render"),
];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {

    // UI (shard 13).
}

/// Cross-shard direct calls the generator emitted as `call_indirect`.
pub(crate) mod addr {}

/// Cross-shard direct calls the generator emitted as `call_indirect`.
pub(crate) mod table {

    pub(crate) use crate::game::fe::feasyncfile::table::UI_LIST_FIRST;
    pub(crate) use crate::game::fe::feasyncfile::table::UI_LIST_NODE_IS_SENTINEL;
}

// ---------------------------------------------------------------------------
// UI screen commands

// ---------------------------------------------------------------------------
// UIState_v13.

thread_local! {
    /// The screen whose `UIScreen_Update` is running, with the VSync count
    /// (`tick::vsync_count`) it was set at.
    static UPDATING: std::cell::Cell<Option<(u32, u32)>> = const { std::cell::Cell::new(None) };
}

// ---------------------------------------------------------------------------
// UI widgets.

// ---------------------------------------------------------------------------
// UI screens and groups.

// ---------------------------------------------------------------------------
// UI screens.

// ---------------------------------------------------------------------------
// Constructors.

// ---------------------------------------------------------------------------
// UI screens.

// ---------------------------------------------------------------------------
// UI commands.

// ---------------------------------------------------------------------------
// UI states.

/// `void UIState_Render(self)` (0x39e6b8): prepare the list and render each
/// visible node.
pub fn ui_state_render(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 11;
        let frame = Frame::open(c, 0x40);
        frame.save(c, S1, 0x10);
        let this = abi::arg(c, 0);
        // (Responsive menus: this state's parts follow the window's edges.)
        let layout = crate::menu_layout::state(c, this);
        c.g[S1][0] = sx(this);
        frame.save(c, S0, 0x20);
        frame.save_ra(c, 0);
        c.g[A0][0] = sx(this.wrapping_add(0x24));
        frame.save_fpr(c, 20, 0x30);
        call_ptr(c, table::UI_LIST_FIRST, 0x0039_e6d8)?;
        c.g[S0][0] = c.g[V0][0];
        if c.g[S0][0] == 0 {
            frame.restore(c, S0, 0x20);
        } else {
            c.cycles += 7;
            c.g[V0][0] = lw_2(c, S1, 0x8);
            c.mtc1(0, 20);
            c.g[A0][0] = Addr(c.g[V0][0] as u32).off(0x70).lh(c);
            c.g[V1][0] = lw_2(c, V0, 0x74);
            let target = c.g[V1][0] as u32;
            c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
            call_ptr(c, target, 0x0039_e6fc)?;
            c.g[V0][0] = lw_2(c, S0, 0x54);
            'nodes: loop {
                c.cycles += 4;
                c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 6) as u32);
                c.g[V0][0] &= 1;
                let hidden = c.g[V0][0] == 0;
                c.g[A1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x40));
                if !hidden {
                    c.cycles += 7;
                    c.g[V0][0] = lw_2(c, S0, 0x48);
                    c.mov_s(12, 20);
                    c.mov_s(13, 20);
                    c.g[A0][0] = Addr(c.g[V0][0] as u32).off(0x88).lh(c);
                    c.g[V1][0] = lw_2(c, V0, 0x8c);
                    let target = c.g[V1][0] as u32;
                    c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, target, 0x0039_e72c)?;
                }
                c.cycles += 5;
                c.g[S0][0] = lw_2(c, S0, 0x4);
                c.g[A0][0] = c.g[S0][0];
                call_ptr(c, table::UI_LIST_NODE_IS_SENTINEL, 0x0039_e738)?;
                if c.g[V0][0] == 0 {
                    c.g[V0][0] = lw_2(c, S0, 0x54);
                    if event_due(c) {
                        deliver_event_here(c, 0x0039_e700);
                    }
                    continue 'nodes;
                }
                c.cycles += 1;
                frame.restore(c, S0, 0x20);
                break 'nodes;
            }
        }
        c.cycles += 5;
        frame.restore(c, S1, 0x10);
        frame.restore_ra(c, 0);
        frame.restore_fpr(c, 20, 0x30);
        frame.close(c);
        layout.finished();
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// `cUIScroll_SetPartsVisible` (0x0039de68).
//
// `void cUIScroll::SetPartsVisible(self, bool visible)`: forward the
// visibility flag to the scroll bar, track and thumb objects.

// ---------------------------------------------------------------------------
// UIState_Update (0x39e510)

// ------------------------------------------------------------ UIScreen_CreateObject

pub(crate) mod oc445_callee {}

// ---------------------------------------------------------------------------
// UIScreen_CreateObjects.

// cUIScroll field offsets (scroll bar widget).
/// Flag word; bit 0: the thumb is resized to the visible fraction.
#[allow(dead_code)]
pub(crate) const CUISCROLL_FLAGS: u32 = 0x14;

/// Owning screen (`UIScreen*`), 0 for none.
#[allow(dead_code)]
pub(crate) const CUISCROLL_SCREEN: u32 = 0x5c;

/// Track, thumb, up arrow, down arrow and extra widgets.
#[allow(dead_code)]
pub(crate) const CUISCROLL_TRACK: u32 = 0x74;

#[allow(dead_code)]
pub(crate) const CUISCROLL_THUMB: u32 = 0x78;

#[allow(dead_code)]
pub(crate) const CUISCROLL_UP: u32 = 0x7c;

#[allow(dead_code)]
pub(crate) const CUISCROLL_DOWN: u32 = 0x80;

#[allow(dead_code)]
pub(crate) const CUISCROLL_EXTRA: u32 = 0x84;

/// Hide mode when the thumb fills the whole track (0 hide all, 1 hide thumb
/// and arrows, 2 hide thumb only).
#[allow(dead_code)]
pub(crate) const CUISCROLL_MODE: u32 = 0x88;

/// Inline label strings played as screen frames when the position moves up
/// or down.
#[allow(dead_code)]
pub(crate) const CUISCROLL_UP_LABEL: u32 = 0x8c;

#[allow(dead_code)]
pub(crate) const CUISCROLL_DOWN_LABEL: u32 = 0xa5;

/// Position, total and visible counts (ints).
#[allow(dead_code)]
pub(crate) const CUISCROLL_POS: u32 = 0xc0;

#[allow(dead_code)]
pub(crate) const CUISCROLL_TOTAL: u32 = 0xc4;

#[allow(dead_code)]
pub(crate) const CUISCROLL_VISIBLE: u32 = 0xc8;

/// `void cUIScroll_SetRange(cUIScroll* self, int pos, int visible, int total)`
/// (0x39da20, `cUIScrollBar_setValues`): plays the up/down label frames of
/// the owning screen when the position moves, stores the range, then sizes
/// and places the thumb on the track (position ratio times the track height,
/// height by the visible fraction, clamped to the track) and shows or hides
/// the arrows and parts by the hide mode.
pub fn cuiscroll_set_range(c: &mut Cpu) {
    guest(c, |c| {
        'b_39dab4: {
            c.cycles += 17;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xb0));
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0xa0));
            c.g[S0][0] = c.g[A0][0];
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x80));
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x70));
            c.g[S2][0] = sx((c.g[S0][0] as u32).wrapping_add(0x8c));
            c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x60));
            c.g[S3][0] = c.g[A1][0];
            c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x50));
            c.g[S4][0] = c.g[A3][0];
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x90));
            c.g[S5][0] = c.g[A2][0];
            c.sd((c.g[SP][0] as u32).wrapping_add(0x40), c.g[RA][0]);
            c.g[RA][0] = sx(0x0039da5c);
            c.g[A0][0] = c.g[S2][0];
            call_ptr(c, 0x00416810, 0x0039da5c)?;
            if c.g[V0][0] == 0u64 {
                c.g[S2][0] = sx((c.g[S0][0] as u32).wrapping_add(0xa5));
                break 'b_39dab4;
            } else {
                c.cycles += 4;
                c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xc0));
                c.g[V0][0] = ((c.g[S3][0] as i64) < (c.g[V0][0] as i64)) as u64;
                if c.g[V0][0] == 0u64 {
                    c.g[S2][0] = sx((c.g[S0][0] as u32).wrapping_add(0xa5));
                    break 'b_39dab4;
                } else {
                    c.cycles += 3;
                    c.g[S1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x5c));
                    if c.g[S1][0] == 0u64 {
                        c.g[S2][0] = sx((c.g[S0][0] as u32).wrapping_add(0xa5));
                        break 'b_39dab4;
                    } else {
                        'b_39dab0: {
                            c.cycles += 9;
                            c.g[RA][0] = sx(0x0039da88);
                            c.g[A0][0] = c.g[S2][0];
                            call_ptr(c, 0x00317670, 0x0039da88)?;
                            c.g[A1][0] = c.g[V0][0];
                            c.g[RA][0] = sx(0x0039da94);
                            c.g[A0][0] = c.g[S1][0];
                            call_ptr(c, 0x0039c778, 0x0039da94)?;
                            c.g[A1][0] = c.g[V0][0];
                            c.g[V0][0] = 0xffff;
                            let t = c.g[A1][0] == c.g[V0][0];
                            c.g[A0][0] = c.g[S1][0];
                            if t {
                                break 'b_39dab0;
                            } else {
                                c.cycles += 3;
                                c.g[A1][0] = c.g[A1][0] & 0xffff;
                                c.g[RA][0] = sx(0x0039dab0);
                                c.g[A2][0] = 0x1;
                                call_ptr(c, 0x0039c870, 0x0039dab0)?;
                                break 'b_39dab0;
                            }
                        }
                        c.cycles += 1;
                        c.g[S2][0] = sx((c.g[S0][0] as u32).wrapping_add(0xa5));
                        break 'b_39dab4;
                    }
                }
            }
        }
        'b_39db14: {
            c.cycles += 4;
            c.g[RA][0] = sx(0x0039dabc);
            c.g[A0][0] = c.g[S2][0];
            call_ptr(c, 0x00416810, 0x0039dabc)?;
            if c.g[V0][0] == 0u64 {
                c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x74));
                break 'b_39db14;
            } else {
                c.cycles += 4;
                c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xc0));
                c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[S3][0] as i64)) as u64;
                if c.g[V0][0] == 0u64 {
                    c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x74));
                    break 'b_39db14;
                } else {
                    c.cycles += 3;
                    c.g[S1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x5c));
                    if c.g[S1][0] == 0u64 {
                        c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x74));
                        break 'b_39db14;
                    } else {
                        'b_39db10: {
                            c.cycles += 9;
                            c.g[RA][0] = sx(0x0039dae8);
                            c.g[A0][0] = c.g[S2][0];
                            call_ptr(c, 0x00317670, 0x0039dae8)?;
                            c.g[A1][0] = c.g[V0][0];
                            c.g[RA][0] = sx(0x0039daf4);
                            c.g[A0][0] = c.g[S1][0];
                            call_ptr(c, 0x0039c778, 0x0039daf4)?;
                            c.g[A1][0] = c.g[V0][0];
                            c.g[V0][0] = 0xffff;
                            let t = c.g[A1][0] == c.g[V0][0];
                            c.g[A0][0] = c.g[S1][0];
                            if t {
                                break 'b_39db10;
                            } else {
                                c.cycles += 3;
                                c.g[A1][0] = c.g[A1][0] & 0xffff;
                                c.g[RA][0] = sx(0x0039db10);
                                c.g[A2][0] = 0x1;
                                call_ptr(c, 0x0039c870, 0x0039db10)?;
                                break 'b_39db10;
                            }
                        }
                        c.cycles += 1;
                        c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x74));
                        break 'b_39db14;
                    }
                }
            }
        }
        'b_39de48: {
            'b_39de44: {
                c.cycles += 4;
                c.sw((c.g[S0][0] as u32).wrapping_add(0xc4), c.g[S4][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0xc0), c.g[S3][0]);
                let t = c.g[A2][0] == 0u64;
                c.sw((c.g[S0][0] as u32).wrapping_add(0xc8), c.g[S5][0]);
                if t {
                    break 'b_39de44;
                } else {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x78));
                    if c.g[V0][0] == 0u64 {
                        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xa0));
                        break 'b_39de48;
                    } else {
                        'b_39dcc8: {
                            'b_39dca8: {
                                c.cycles += 32;
                                c.ldl(3, (c.g[A2][0] as u32).wrapping_add(0x4b));
                                c.ldr(3, (c.g[A2][0] as u32).wrapping_add(0x44));
                                c.g[A0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x4c));
                                c.sdl(3, (c.g[SP][0] as u32).wrapping_add(0x7));
                                c.sdr(3, c.g[SP][0] as u32);
                                c.sw((c.g[SP][0] as u32).wrapping_add(0x8), c.g[A0][0]);
                                c.ldl(8, (c.g[V0][0] as u32).wrapping_add(0x4b));
                                c.ldr(8, (c.g[V0][0] as u32).wrapping_add(0x44));
                                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                                c.sdl(8, (c.g[SP][0] as u32).wrapping_add(0x17));
                                c.sdr(8, (c.g[SP][0] as u32).wrapping_add(0x10));
                                c.sw((c.g[SP][0] as u32).wrapping_add(0x18), c.g[V1][0]);
                                c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                                c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                                c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0xa0));
                                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xa4));
                                let t = c.g[V1][0] as u32;
                                c.g[RA][0] = sx(0x0039db78);
                                c.g[A0][0] =
                                    sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                call_ptr(c, t, 0x0039db78)?;
                                c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x78));
                                c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
                                c.g[S1][0] = c.g[A1][0];
                                c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                                c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0xa0));
                                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xa4));
                                let t = c.g[V1][0] as u32;
                                c.g[RA][0] = sx(0x0039db98);
                                c.g[A0][0] =
                                    sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                call_ptr(c, t, 0x0039db98)?;
                                c.g[A0][0] = c.g[S0][0];
                                c.g[RA][0] = sx(0x0039dba4);
                                c.g[A1][0] = 0x1;
                                call_ptr(c, 0x0039de68, 0x0039dba4)?;
                                c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xc4));
                                let t = c.g[V1][0] == 0u64;
                                c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x4));
                                if t {
                                    break 'b_39dca8;
                                } else {
                                    'b_39dc14: {
                                        c.cycles += 4;
                                        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x14));
                                        c.g[V0][0] = c.g[V0][0] & 0x1;
                                        let t = c.g[V0][0] == 0u64;
                                        c.lwc1(6, (c.g[SP][0] as u32).wrapping_add(0x24));
                                        if t {
                                            break 'b_39dc14;
                                        } else {
                                            c.cycles += 20;
                                            c.lwc1(1, (c.g[S0][0] as u32).wrapping_add(0xc0));
                                            c.cvt_s_w(1, 1);
                                            c.mtc1(3, 5);
                                            c.cvt_s_w(5, 5);
                                            c.lwc1(3, (c.g[SP][0] as u32).wrapping_add(0x4));
                                            c.lwc1(0, (c.g[S0][0] as u32).wrapping_add(0xc8));
                                            c.cvt_s_w(0, 0);
                                            c.lwc1(2, c.g[SP][0] as u32);
                                            c.lwc1(4, (c.g[SP][0] as u32).wrapping_add(0x20));
                                            c.div_s(1, 1, 5);
                                            c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x10));
                                            c.div_s(0, 0, 5);
                                            c.swc1(4, (c.g[SP][0] as u32).wrapping_add(0x30));
                                            c.mul_s(1, 6, 1);
                                            c.mul_s(0, 6, 0);
                                            c.add_s(3, 3, 1);
                                            c.c_lt_s(6, 0);
                                            c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x34));
                                            let t = !c.fcc();
                                            c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x14));
                                            if t {
                                                break 'b_39dc14;
                                            } else {
                                                c.cycles += 1;
                                                c.swc1(6, (c.g[SP][0] as u32).wrapping_add(0x34));
                                                break 'b_39dc14;
                                            }
                                        }
                                    }
                                    'b_39dc60: {
                                        c.cycles += 3;
                                        c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x7c));
                                        if c.g[A2][0] == 0u64 {
                                            c.g[A2][0] =
                                                c.lw((c.g[S0][0] as u32).wrapping_add(0x80));
                                            break 'b_39dc60;
                                        } else {
                                            'b_39dc48: {
                                                c.cycles += 3;
                                                c.g[V0][0] =
                                                    c.lw((c.g[S0][0] as u32).wrapping_add(0xc0));
                                                let t = c.g[V0][0] != 0u64;
                                                c.g[V0][0] =
                                                    c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                                                if t {
                                                    break 'b_39dc48;
                                                } else {
                                                    c.cycles += 7;
                                                    c.g[A1][0] = 0u64;
                                                    c.g[A0][0] = c
                                                        .lh((c.g[V0][0] as u32).wrapping_add(0x48));
                                                    c.g[V1][0] = c
                                                        .lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                                                    let t = c.g[V1][0] as u32;
                                                    c.g[RA][0] = sx(0x0039dc40);
                                                    c.g[A0][0] = sx((c.g[A2][0] as u32)
                                                        .wrapping_add(c.g[A0][0] as u32));
                                                    call_ptr(c, t, 0x0039dc40)?;
                                                    let t = true;
                                                    c.g[A2][0] = c
                                                        .lw((c.g[S0][0] as u32).wrapping_add(0x80));
                                                    if t {
                                                        break 'b_39dc60;
                                                    } else {
                                                        break 'b_39dc48;
                                                    }
                                                }
                                            }
                                            c.cycles += 6;
                                            c.g[A1][0] = 0x1;
                                            c.g[A0][0] =
                                                c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                                            c.g[V1][0] =
                                                c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                                            let t = c.g[V1][0] as u32;
                                            c.g[RA][0] = sx(0x0039dc5c);
                                            c.g[A0][0] =
                                                sx((c.g[A2][0] as u32)
                                                    .wrapping_add(c.g[A0][0] as u32));
                                            call_ptr(c, t, 0x0039dc5c)?;
                                            c.g[A2][0] =
                                                c.lw((c.g[S0][0] as u32).wrapping_add(0x80));
                                            break 'b_39dc60;
                                        }
                                    }
                                    c.cycles += 2;
                                    let t = c.g[A2][0] == 0u64;
                                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x34));
                                    if t {
                                        break 'b_39dcc8;
                                    } else {
                                        'b_39dc90: {
                                            'b_39dc8c: {
                                                c.cycles += 7;
                                                c.g[V0][0] =
                                                    c.lw((c.g[S0][0] as u32).wrapping_add(0xc0));
                                                c.g[V1][0] =
                                                    c.lw((c.g[S0][0] as u32).wrapping_add(0xc8));
                                                c.g[A0][0] =
                                                    c.lw((c.g[S0][0] as u32).wrapping_add(0xc4));
                                                c.g[V0][0] = sx((c.g[V0][0] as u32)
                                                    .wrapping_add(c.g[V1][0] as u32));
                                                c.g[V0][0] = ((c.g[V0][0] as i64)
                                                    < (c.g[A0][0] as i64))
                                                    as u64;
                                                let t = c.g[V0][0] != 0u64;
                                                c.g[V0][0] =
                                                    c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                                                if t {
                                                    break 'b_39dc8c;
                                                } else {
                                                    c.cycles += 2;
                                                    let t = true;
                                                    c.g[A1][0] = 0u64;
                                                    if t {
                                                        break 'b_39dc90;
                                                    } else {
                                                        break 'b_39dc8c;
                                                    }
                                                }
                                            }
                                            c.cycles += 1;
                                            c.g[A1][0] = 0x1;
                                            break 'b_39dc90;
                                        }
                                        c.cycles += 6;
                                        c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                                        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                                        let t = c.g[V1][0] as u32;
                                        c.g[RA][0] = sx(0x0039dca0);
                                        c.g[A0][0] =
                                            sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                        call_ptr(c, t, 0x0039dca0)?;
                                        let t = true;
                                        c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x34));
                                        if t {
                                            break 'b_39dcc8;
                                        } else {
                                            break 'b_39dca8;
                                        }
                                    }
                                }
                            }
                            c.cycles += 8;
                            c.lwc1(1, c.g[SP][0] as u32);
                            c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0x20));
                            c.lwc1(3, (c.g[SP][0] as u32).wrapping_add(0x24));
                            c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x14));
                            c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x10));
                            c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x30));
                            c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x34));
                            c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x34));
                            break 'b_39dcc8;
                        }
                        'b_39de10: {
                            'b_39ddb4: {
                                c.cycles += 5;
                                c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x24));
                                c.c_eq_s(1, 0);
                                let t = !c.fcc();
                                c.g[V0][0] = 0x1;
                                if t {
                                    break 'b_39ddb4;
                                } else {
                                    'b_39dd90: {
                                        'b_39dd80: {
                                            'b_39dd54: {
                                                'b_39dd20: {
                                                    c.cycles += 3;
                                                    c.g[V1][0] = c
                                                        .lw((c.g[S0][0] as u32).wrapping_add(0x88));
                                                    let t = c.g[V1][0] == c.g[V0][0];
                                                    c.g[V0][0] =
                                                        ((c.g[V1][0] as i64) < 2i64) as u64;
                                                    if t {
                                                        break 'b_39dd20;
                                                    } else {
                                                        'b_39dd10: {
                                                            'b_39dd00: {
                                                                c.cycles += 2;
                                                                let t = c.g[V0][0] == 0u64;
                                                                c.g[V0][0] = 0x2;
                                                                if t {
                                                                    break 'b_39dd00;
                                                                } else {
                                                                    c.cycles += 2;
                                                                    if c.g[V1][0] == 0u64 {
                                                                        c.g[A0][0] = c.g[S0][0];
                                                                        break 'b_39dd10;
                                                                    } else {
                                                                        c.cycles += 2;
                                                                        let t = true;
                                                                        c.g[V0][0] = c.lw((c.g[S0]
                                                                            [0]
                                                                            as u32)
                                                                            .wrapping_add(0x78));
                                                                        if t {
                                                                            break 'b_39de10;
                                                                        } else {
                                                                            break 'b_39dd00;
                                                                        }
                                                                    }
                                                                }
                                                            }
                                                            c.cycles += 2;
                                                            if c.g[V1][0] == c.g[V0][0] {
                                                                c.g[A2][0] = c
                                                                    .lw((c.g[S0][0] as u32)
                                                                        .wrapping_add(0x7c));
                                                                break 'b_39dd54;
                                                            } else {
                                                                c.cycles += 2;
                                                                let t = true;
                                                                c.g[V0][0] = c
                                                                    .lw((c.g[S0][0] as u32)
                                                                        .wrapping_add(0x78));
                                                                if t {
                                                                    break 'b_39de10;
                                                                } else {
                                                                    break 'b_39dd10;
                                                                }
                                                            }
                                                        }
                                                        c.cycles += 4;
                                                        c.g[RA][0] = sx(0x0039dd18);
                                                        c.g[A1][0] = 0u64;
                                                        call_ptr(c, 0x0039de68, 0x0039dd18)?;
                                                        let t = true;
                                                        c.g[V0][0] = c
                                                            .lw((c.g[S0][0] as u32)
                                                                .wrapping_add(0x78));
                                                        if t {
                                                            break 'b_39de10;
                                                        } else {
                                                            break 'b_39dd20;
                                                        }
                                                    }
                                                }
                                                'b_39dd40: {
                                                    c.cycles += 3;
                                                    c.g[A2][0] = c
                                                        .lw((c.g[S0][0] as u32).wrapping_add(0x7c));
                                                    let t = c.g[A2][0] == 0u64;
                                                    c.g[A1][0] = 0u64;
                                                    if t {
                                                        break 'b_39dd40;
                                                    } else {
                                                        c.cycles += 5;
                                                        c.g[V0][0] = c
                                                            .lw((c.g[A2][0] as u32)
                                                                .wrapping_add(0x8));
                                                        c.g[A0][0] = c
                                                            .lh((c.g[V0][0] as u32)
                                                                .wrapping_add(0x48));
                                                        c.g[V1][0] = c
                                                            .lw((c.g[V0][0] as u32)
                                                                .wrapping_add(0x4c));
                                                        let t = c.g[V1][0] as u32;
                                                        c.g[RA][0] = sx(0x0039dd40);
                                                        c.g[A0][0] = sx((c.g[A2][0] as u32)
                                                            .wrapping_add(c.g[A0][0] as u32));
                                                        call_ptr(c, t, 0x0039dd40)?;
                                                        break 'b_39dd40;
                                                    }
                                                }
                                                c.cycles += 3;
                                                c.g[A2][0] =
                                                    c.lw((c.g[S0][0] as u32).wrapping_add(0x80));
                                                let t = c.g[A2][0] == 0u64;
                                                c.g[A1][0] = 0u64;
                                                if t {
                                                    break 'b_39dd90;
                                                } else {
                                                    c.cycles += 2;
                                                    let t = true;
                                                    c.g[V0][0] =
                                                        c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                                                    if t {
                                                        break 'b_39dd80;
                                                    } else {
                                                        break 'b_39dd54;
                                                    }
                                                }
                                            }
                                            'b_39dd70: {
                                                c.cycles += 2;
                                                let t = c.g[A2][0] == 0u64;
                                                c.g[A1][0] = 0x1;
                                                if t {
                                                    break 'b_39dd70;
                                                } else {
                                                    c.cycles += 5;
                                                    c.g[V0][0] =
                                                        c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                                                    c.g[A0][0] = c
                                                        .lh((c.g[V0][0] as u32).wrapping_add(0x48));
                                                    c.g[V1][0] = c
                                                        .lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                                                    let t = c.g[V1][0] as u32;
                                                    c.g[RA][0] = sx(0x0039dd70);
                                                    c.g[A0][0] = sx((c.g[A2][0] as u32)
                                                        .wrapping_add(c.g[A0][0] as u32));
                                                    call_ptr(c, t, 0x0039dd70)?;
                                                    break 'b_39dd70;
                                                }
                                            }
                                            c.cycles += 3;
                                            c.g[A2][0] =
                                                c.lw((c.g[S0][0] as u32).wrapping_add(0x80));
                                            let t = c.g[A2][0] == 0u64;
                                            c.g[A1][0] = 0x1;
                                            if t {
                                                break 'b_39dd90;
                                            } else {
                                                c.cycles += 1;
                                                c.g[V0][0] =
                                                    c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                                                break 'b_39dd80;
                                            }
                                        }
                                        c.cycles += 4;
                                        c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                                        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                                        let t = c.g[V1][0] as u32;
                                        c.g[RA][0] = sx(0x0039dd90);
                                        c.g[A0][0] =
                                            sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                        call_ptr(c, t, 0x0039dd90)?;
                                        break 'b_39dd90;
                                    }
                                    c.cycles += 9;
                                    c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x78));
                                    c.g[A1][0] = 0u64;
                                    c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                                    let t = c.g[V1][0] as u32;
                                    c.g[RA][0] = sx(0x0039ddac);
                                    c.g[A0][0] =
                                        sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                    call_ptr(c, t, 0x0039ddac)?;
                                    let t = true;
                                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x78));
                                    if t {
                                        break 'b_39de10;
                                    } else {
                                        break 'b_39ddb4;
                                    }
                                }
                            }
                            'b_39ddd4: {
                                c.cycles += 3;
                                c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x84));
                                let t = c.g[A2][0] == 0u64;
                                c.g[A1][0] = 0x1;
                                if t {
                                    break 'b_39ddd4;
                                } else {
                                    c.cycles += 5;
                                    c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                                    let t = c.g[V1][0] as u32;
                                    c.g[RA][0] = sx(0x0039ddd4);
                                    c.g[A0][0] =
                                        sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                    call_ptr(c, t, 0x0039ddd4)?;
                                    break 'b_39ddd4;
                                }
                            }
                            c.cycles += 15;
                            c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x78));
                            c.g[A1][0] = 0x1;
                            c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                            c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                            c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                            let t = c.g[V1][0] as u32;
                            c.g[RA][0] = sx(0x0039ddf0);
                            c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                            call_ptr(c, t, 0x0039ddf0)?;
                            c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x74));
                            c.g[A1][0] = 0x1;
                            c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                            c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                            c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                            let t = c.g[V1][0] as u32;
                            c.g[RA][0] = sx(0x0039de0c);
                            c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                            call_ptr(c, t, 0x0039de0c)?;
                            c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x78));
                            break 'b_39de10;
                        }
                        c.cycles += 13;
                        c.g[A1][0] = c.g[S1][0];
                        c.ldl(8, (c.g[SP][0] as u32).wrapping_add(0x17));
                        c.ldr(8, (c.g[SP][0] as u32).wrapping_add(0x10));
                        c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x18));
                        c.sdl(8, (c.g[V0][0] as u32).wrapping_add(0x4b));
                        c.sdr(8, (c.g[V0][0] as u32).wrapping_add(0x44));
                        c.sw((c.g[V0][0] as u32).wrapping_add(0x4c), c.g[V1][0]);
                        c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x78));
                        c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                        c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0xa8));
                        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xac));
                        let t = c.g[V1][0] as u32;
                        c.g[RA][0] = sx(0x0039de44);
                        c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                        call_ptr(c, t, 0x0039de44)?;
                        break 'b_39de44;
                    }
                }
            }
            c.cycles += 1;
            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xa0));
            break 'b_39de48;
        }
        c.cycles += 8;
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x90));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x40));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xb0));
        c.pc = t;
        Ok(())
    })
}

/// `void cUISlider::render2D(cUISlider* self, float dx, float dy)` (0x39e130).
/// The slider keeps two vtable objects: the first end at `+0x88` and the
/// second at `+0x8c`. Both are drawn at the slider's position plus (dx, dy).
/// The second end is first moved along the first end's track: its x becomes
/// `pos.x + (s1.x - s2.x) / (count - 1) * step`, with `step` at `+0x74` and
/// `count` at `+0x78`, where s1 and s2 are the two ends' sizes.
pub fn c_ui_slider_render(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 9;
        let frame = Frame::open(c, 0x70);
        frame.save(c, S0, 0x50);
        frame.save_fpr(c, 21, 0x68);
        frame.save_fpr(c, 20, 0x60);
        c.g[S0][0] = c.g[A0][0];
        frame.save_ra(c, 0x40);
        let this = c.g[S0][0] as u32;
        c.g[A1][0] = Addr(this).off(0x88).lw(c);
        if c.g[A1][0] != 0 {
            c.cycles += 3;
            c.g[V0][0] = Addr(this).off(0x8c).lw(c);
            if c.g[V0][0] != 0 {
                c_ui_slider_render_ends(c, this)?;
            }
        }
        frame.restore(c, S0, 0x50);
        c.cycles += 5;
        frame.restore_ra(c, 0x40);
        frame.restore_fpr(c, 21, 0x68);
        frame.restore_fpr(c, 20, 0x60);
        frame.close(c);
        Ok(())
    })
}

/// The body of [`c_ui_slider_render`] once both ends exist: render the first
/// end, size both ends, place the second end, render it.
pub(crate) fn c_ui_slider_render_ends(c: &mut Cpu, this: u32) -> Flow {
    let s = sp(c);
    let a = c.g[A1][0] as u32;
    c.cycles += 68;
    c.lwc1(20, this.wrapping_add(0x44));
    c.lwc1(21, this.wrapping_add(0x48));
    c.g[V0][0] = Addr(a).off(8).lw(c);
    c.add_s(20, 12, 20);
    c.add_s(21, 13, 21);
    let vt = c.g[V0][0];
    let end = VSlot::read(c, vt, 0x88);
    c.g[A0][0] = end.delta;
    c.g[V1][0] = end.func;
    c.mov_s(12, 20);
    c.g[A0][0] = end.this(c.g[A1][0]);
    let t = c.g[V1][0] as u32;
    c.mov_s(13, 21);
    call_ptr(c, t, 0x0039_e18c)?;

    // First end drawn. Copy its position (12 bytes at +0x44) to the stack
    // at sp+0, then size it into s1 (sp+0x10).
    let o = Addr(this).off(0x88).lw(c) as u32;
    c.g[A0][0] = o as u64;
    c.g[A1][0] = sx(s.wrapping_add(0x10));
    c.ldl(2, o.wrapping_add(0x4b));
    c.ldr(2, o.wrapping_add(0x44));
    c.g[V1][0] = Addr(o).off(0x4c).lw(c);
    c.sdl(2, s.wrapping_add(7));
    c.sdr(2, s);
    let v1 = c.g[V1][0];
    Addr(s).off(8).sw(c, v1);
    c.g[V0][0] = Addr(o).off(8).lw(c);
    let vt = c.g[V0][0];
    let size1 = VSlot::read(c, vt, 0xa0);
    c.g[V1][0] = size1.delta;
    c.g[A2][0] = size1.func;
    let t = c.g[A2][0] as u32;
    c.g[A0][0] = size1.this(c.g[A0][0]);
    call_ptr(c, t, 0x0039_e1c0)?;

    // Second end sized into s2 (sp+0x20).
    c.g[A3][0] = Addr(this).off(0x8c).lw(c);
    c.g[A1][0] = sx(s.wrapping_add(0x20));
    let b = c.g[A3][0] as u32;
    c.g[V0][0] = Addr(b).off(8).lw(c);
    let vt = c.g[V0][0];
    let size2 = VSlot::read(c, vt, 0xa0);
    c.g[A0][0] = size2.delta;
    c.g[V1][0] = size2.func;
    let t = c.g[V1][0] as u32;
    c.g[A0][0] = size2.this(c.g[A3][0]);
    call_ptr(c, t, 0x0039_e1dc)?;

    // Place the second end: x = pos.x + (s1.x - s2.x) / (count - 1) * step.
    c.lwc1(2, this.wrapping_add(0x78));
    c.cvt_s_w(2, 2);
    c.lwc1(0, s.wrapping_add(0x20));
    c.lwc1(1, s.wrapping_add(0x10));
    c.lwc1(4, this.wrapping_add(0x74));
    c.cvt_s_w(4, 4);
    c.g[AT][0] = 0x3f80_0000;
    c.mtc1(1, 3);
    c.mov_s(12, 20);
    c.sub_s(1, 1, 0);
    c.g[V0][0] = Addr(this).off(0x8c).lw(c);
    c.sub_s(2, 2, 3);
    c.mov_s(13, 21);
    let b = c.g[V0][0] as u32;
    c.ldl(3, b.wrapping_add(0x4b));
    c.ldr(3, b.wrapping_add(0x44));
    c.g[A0][0] = Addr(b).off(0x4c).lw(c);
    c.sdl(3, s.wrapping_add(0x37));
    c.sdr(3, s.wrapping_add(0x30));
    let a0 = c.g[A0][0];
    Addr(s).off(0x38).sw(c, a0);
    c.div_s(1, 1, 2);
    c.lwc1(0, s);
    c.mul_s(1, 1, 4);
    c.add_s(0, 0, 1);
    c.swc1(0, s.wrapping_add(0x30));
    c.ldl(7, s.wrapping_add(0x37));
    c.ldr(7, s.wrapping_add(0x30));
    c.g[V1][0] = Addr(s).off(0x38).lw(c);
    c.sdl(7, b.wrapping_add(0x4b));
    c.sdr(7, b.wrapping_add(0x44));
    let v1 = c.g[V1][0];
    Addr(b).off(0x4c).sw(c, v1);

    // Render the second end.
    c.g[A1][0] = Addr(this).off(0x8c).lw(c);
    let b2 = c.g[A1][0];
    c.g[V0][0] = Addr(b2 as u32).off(8).lw(c);
    let vt = c.g[V0][0];
    let draw2 = VSlot::read(c, vt, 0x88);
    c.g[A0][0] = draw2.delta;
    c.g[V1][0] = draw2.func;
    let t = c.g[V1][0] as u32;
    c.g[A0][0] = draw2.this(b2);
    call_ptr(c, t, 0x0039_e26c)?;
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::fakes;

    use crate::difftest::fakes::machine;

    use crate::difftest::Rng;
    use crate::difftest::DATA;

    pub(crate) use crate::game::fe::feasyncfile::tests::base_11 as base_4;

    pub(crate) use crate::game::fe::feasyncfile::tests::w_2 as w;

    use ssx3_ee as ee;

    // -----------------------------------------------------------------------
    // 0x39ce48 UIScreen_CmdBeginTransitionOut.

    // --------------------------------------------------------------- UI screen

    // ---------------------------------------------------------------- UI

    // ------------------------------------------------------------------
    // UI.

    // -----------------------------------------------------------------------
    // UI screens and states.

    // ------------------------------------------------------------------
    // UI commands.

    // ------------------------------------------------------------------
    // UI.

    #[test]
    fn ui_state_render_matches() {
        check(
            ssx3_ee::s13::f_0039e6b8__generated,
            ui_state_render,
            20,
            &|c, seed| {
                let _r = base_4(c, seed, 0x39e6b8, 2);
                let this = DATA + 0x1000;
                c.g[A0][0] = this as u64;
                let list = this + 0x24;
                let sentinel = DATA + 0x5000;
                w(c, sentinel, sentinel);
                w(c, sentinel + 4, sentinel);
                if seed % 3 == 0 {
                    w(c, list + 4, sentinel);
                } else {
                    let node = DATA + 0x2000;
                    w(c, list + 4, node);
                    w(c, node, sentinel);
                    w(c, node + 4, sentinel);
                    w(c, node + 0x54, if seed % 2 == 0 { 0 } else { 1 << 6 });
                    w(c, node + 0x48, DATA + 0x3000);
                    w(c, DATA + 0x3000, DATA + 0x3100);
                    c.bus.write16(DATA + 0x3100 + 0x88, 0x40);
                    w(c, DATA + 0x3100 + 0x8c, 0);
                }
                w(c, this + 8, DATA + 0x4000);
                w(c, DATA + 0x4000, DATA + 0x4100);
                c.bus.write16(DATA + 0x4100 + 0x70, 0);
                w(c, DATA + 0x4100 + 0x74, 0);
            },
        );
    }

    // ------------------------------------------------------------- UI dtor

    // ------------------------------------------------------------------- UI

    use std::sync::atomic::AtomicUsize;

    /// Gate word of this module's fakes (in the machine's own RAM) and the
    /// word the font fake returns.
    pub(crate) const OC1081_CTRL: u32 = DATA + 0xf_a000;

    pub(crate) const OC1081_FONT_RESULT: u32 = OC1081_CTRL + 4;

    pub(crate) const OC1081_MAGIC: u32 = 0x1081_c0de;

    pub(crate) const OC1081_SELF: u32 = DATA + 0x1000;

    pub(crate) const OC1081_SCREEN: u32 = DATA + 0x2000;

    pub(crate) const OC1081_TRACK: u32 = DATA + 0x3000;

    pub(crate) const OC1081_THUMB: u32 = DATA + 0x3100;

    pub(crate) const OC1081_UP: u32 = DATA + 0x3200;

    pub(crate) const OC1081_DOWN: u32 = DATA + 0x3300;

    pub(crate) const OC1081_EXTRA: u32 = DATA + 0x3400;

    pub(crate) const OC1081_VT: u32 = DATA + 0x4000;

    /// The fake callee: logs the call like `fakes::fake_call`, then gives the
    /// callees whose result steers the function a controlled result.
    pub(crate) fn oc1081_fake_call(c: &mut Cpu, addr: u32) {
        let a0 = c.g[A0][0] as u32;
        let a1 = c.g[A1][0] as u32;
        let ra = c.g[RA][0] as u32;
        let first = if addr == 0x0041_6810 {
            c.bus.read8(a0)
        } else {
            0
        };
        fakes::fake_call(c, addr);
        if c.pc != ra {
            return;
        }
        match addr {
            // strlen: empty or not by the first byte.
            0x0041_6810 => c.g[V0][0] = (first != 0) as u64,
            // UIScreen_LookupValue: "no frame" (0xffff) or a frame number.
            0x0039_c778 => {
                c.g[V0][0] = if a1 & 0x10 != 0 {
                    0xffff
                } else {
                    (a1 & 0x7fff) as u64
                }
            }
            // cUITextScroll_GetFont: the font, or none.
            0x003a_12d0 => c.g[V0][0] = c.bus.read32(OC1081_FONT_RESULT) as u64,
            _ => {}
        }
    }

    macro_rules! oc1081_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC1081_CTRL) != OC1081_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc1081_fake_call(c, $addr);
                }
            )*
            pub(crate) fn oc1081_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc1081_fakes!(
        (
            oc1081_fk_strlen,
            OC1081_PREV_STRLEN,
            ee::s15::OVERRIDE_00416810,
            ee::s15::f_00416810__generated,
            0x0041_6810
        ),
        (
            oc1081_fk_hash,
            OC1081_PREV_HASH,
            ee::s10::OVERRIDE_00317670,
            ee::s10::f_00317670__generated,
            0x0031_7670
        ),
        (
            oc1081_fk_lookup,
            OC1081_PREV_LOOKUP,
            ee::s13::OVERRIDE_0039C778,
            ee::s13::f_0039c778__generated,
            0x0039_c778
        ),
        (
            oc1081_fk_thread,
            OC1081_PREV_THREAD,
            ee::s13::OVERRIDE_0039C870,
            ee::s13::f_0039c870__generated,
            0x0039_c870
        ),
        (
            oc1081_fk_parts,
            OC1081_PREV_PARTS,
            ee::s13::OVERRIDE_0039DE68,
            ee::s13::f_0039de68__generated,
            0x0039_de68
        ),
        (
            oc1081_fk_font,
            OC1081_PREV_FONT,
            ee::s13::OVERRIDE_003A12D0,
            ee::s13::f_003a12d0__generated,
            0x003a_12d0
        ),
        (
            oc1081_fk_measure,
            OC1081_PREV_MEASURE,
            ee::s12::OVERRIDE_003921F0,
            ee::s12::f_003921f0__generated,
            0x0039_21f0
        ),
        (
            oc1081_fk_print,
            OC1081_PREV_PRINT,
            ee::s12::OVERRIDE_00391E30,
            ee::s12::f_00391e30__generated,
            0x0039_1e30
        ),
        (
            oc1081_fk_align,
            OC1081_PREV_ALIGN,
            ee::s13::OVERRIDE_0039FEB8,
            ee::s13::f_0039feb8__generated,
            0x0039_feb8
        ),
        (
            oc1081_fk_range,
            OC1081_PREV_RANGE,
            ee::s13::OVERRIDE_0039DA20,
            ee::s13::f_0039da20__generated,
            0x0039_da20
        ),
    );

    pub(crate) fn oc1081_gate(c: &mut Cpu) {
        oc1081_install_fakes();
        c.bus.write32(OC1081_CTRL, OC1081_MAGIC);
        c.bus.write32(OC1081_FONT_RESULT, 0);
    }

    /// The widget vtable: slots 0x48 (show), 0x80 (pre-render), 0xa0 and
    /// 0xa8 (get/set size) call fakes with a random `this` delta.
    pub(crate) fn oc1081_vtable(c: &mut Cpu, r: &mut crate::difftest::Rng) {
        for (i, off) in [0x48u32, 0x80, 0xa0, 0xa8].into_iter().enumerate() {
            let delta = (r.next_u32() as i16 as i32 & !3) as u32;
            c.bus.write16(OC1081_VT + off, delta as u16);
            c.bus
                .write32(OC1081_VT + off + 4, fakes::FAKE + 0x10 * i as u32);
        }
    }

    pub(crate) fn oc1081_widget(c: &mut Cpu, r: &mut crate::difftest::Rng, at: u32) {
        c.bus.write32(at + 8, OC1081_VT);
        for k in [0x44u32, 0x48, 0x4c] {
            c.bus.write32(at + k, r.f32(100.0));
        }
    }

    /// `cUIScroll_SetRange`: label frames on a moving position (string empty
    /// or not, screen or none, frame found or not), missing track/thumb,
    /// total zero, thumb resizing, arrows by position, the three hide modes,
    /// full and partial thumbs.
    #[test]
    fn cuiscroll_set_range_matches() {
        fakes::covered(
            ee::s13::f_0039da20__generated,
            cuiscroll_set_range,
            300,
            &|c, seed| {
                let mut r = machine(c, seed, 0x39da20, 10);
                oc1081_gate(c);
                oc1081_vtable(c, &mut r);
                let me = OC1081_SELF;
                for k in 0..0x40 {
                    c.bus.write32(me + 4 * k, r.next_u32());
                }
                // Labels: empty or a short name.
                c.bus.write8(
                    me + CUISCROLL_UP_LABEL,
                    if seed % 3 == 0 { 0 } else { b'u' },
                );
                c.bus.write8(
                    me + CUISCROLL_DOWN_LABEL,
                    if seed % 5 < 2 { 0 } else { b'd' },
                );
                c.bus.write32(
                    me + CUISCROLL_SCREEN,
                    if seed % 7 == 0 { 0 } else { OC1081_SCREEN },
                );
                let old_pos = (r.next_u32() % 20) as i32;
                c.bus.write32(me + CUISCROLL_POS, old_pos as u32);
                let flags = if seed % 4 < 3 { 1 } else { 0 };
                c.bus
                    .write32(me + CUISCROLL_FLAGS, flags | (r.next_u32() & !1));
                let mode = [0u32, 1, 2, 3, 0xffff_ffff, r.next_u32()][(seed / 3 % 6) as usize];
                c.bus.write32(me + CUISCROLL_MODE, mode);
                let widgets = [
                    (CUISCROLL_TRACK, OC1081_TRACK, seed % 13 == 1),
                    (CUISCROLL_THUMB, OC1081_THUMB, seed % 11 == 2),
                    (CUISCROLL_UP, OC1081_UP, seed % 5 == 3),
                    (CUISCROLL_DOWN, OC1081_DOWN, seed % 6 == 4),
                    (CUISCROLL_EXTRA, OC1081_EXTRA, seed % 3 == 1),
                ];
                for (off, at, none) in widgets {
                    c.bus.write32(me + off, if none { 0 } else { at });
                    oc1081_widget(c, &mut r, at);
                }
                // The sizes the getters would produce (the fakes leave them).
                let frame = c.g[SP][0] as u32 - 0xb0;
                let ty = r.f32(60.0);
                let ny = if seed % 2 == 0 { ty } else { r.f32(60.0) };
                c.bus.write32(frame + 0x20, r.f32(50.0));
                c.bus.write32(frame + 0x24, ty);
                c.bus.write32(frame + 0x30, r.f32(50.0));
                c.bus.write32(frame + 0x34, ny);
                // Arguments: pos, visible, total.
                let total = if seed % 9 == 5 {
                    0
                } else {
                    1 + r.next_u32() % 30
                };
                let pos = match seed % 4 {
                    0 => old_pos as u32 + 1 + r.next_u32() % 5,
                    1 => (old_pos as u32).saturating_sub(1 + r.next_u32() % 5),
                    2 => old_pos as u32,
                    _ => 0,
                };
                c.g[A0][0] = sx(me);
                c.g[A1][0] = pos as u64;
                c.g[A2][0] = (r.next_u32() % 12) as u64;
                c.g[A3][0] = total as u64;
                c.pc = 0x0039_da20;
            },
        );
    }

    pub(crate) const SEEDS_9: u32 = 200;

    /// A vtable slot: `{ short delta; short; void (*fn)() }` at `off`.
    pub(crate) fn oc1083_put_slot(c: &mut Cpu, vt: u32, off: u32, delta: u32, func: u32) {
        c.bus.write16(vt + off, delta as u16);
        c.bus.write32(vt + off + 4, func);
    }

    /// A random small signed slot delta (a multiple of 4).
    pub(crate) fn oc1083_slot_delta(r: &mut Rng) -> u32 {
        (r.next_u32() as i16 as i32 & !3) as u32
    }

    /// The slider's fixture: self at DATA+0x1000, ends `a` and `b` at
    /// DATA+0x2000 and DATA+0x3000 with vtables at +0x2200 and +0x3200.
    #[test]
    fn c_ui_slider_render_matches() {
        check(
            ssx3_ee::s13::f_0039e130__generated,
            c_ui_slider_render,
            SEEDS_9,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x39e1_3000, 4);
                let this = DATA + 0x1000;
                let a = DATA + 0x2000;
                let b = DATA + 0x3000;
                let va = DATA + 0x2200;
                let vb = DATA + 0x3200;
                c.bus
                    .write32(this + 0x88, if seed % 7 == 0 { 0 } else { a });
                c.bus
                    .write32(this + 0x8c, if seed % 7 == 1 { 0 } else { b });
                c.bus.write32(this + 0x44, r.edge_f32());
                c.bus.write32(this + 0x48, r.edge_f32());
                c.bus.write32(this + 0x74, r.next_u32() % 9);
                c.bus.write32(this + 0x78, 1 + r.next_u32() % 6);
                c.bus.write32(a + 8, va);
                c.bus.write32(b + 8, vb);
                for obj in [a, b] {
                    c.bus.write32(obj + 0x44, r.edge_f32());
                    c.bus.write32(obj + 0x48, r.edge_f32());
                    c.bus.write32(obj + 0x4c, r.edge_f32());
                }
                let d = oc1083_slot_delta(&mut r);
                oc1083_put_slot(c, va, 0x88, d, fakes::FAKE);
                let d = oc1083_slot_delta(&mut r);
                oc1083_put_slot(c, va, 0xa0, d, fakes::FAKE + 0x10);
                let d = oc1083_slot_delta(&mut r);
                oc1083_put_slot(c, vb, 0x88, d, fakes::FAKE + 0x20);
                let d = oc1083_slot_delta(&mut r);
                oc1083_put_slot(c, vb, 0xa0, d, fakes::FAKE + 0x30);
                c.g[A0][0] = this as u64;
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
            },
        );
    }
}
