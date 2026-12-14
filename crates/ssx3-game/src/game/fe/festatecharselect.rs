//! `src/fe/festatecharselect.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::call_ptr;
use crate::call::guest;

use crate::events::deliver_event_here;
use crate::events::event_due;

use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::vu0::Src;
use ssx3_ee_rt::vu0::W;
use ssx3_ee_rt::vu0::X;
use ssx3_ee_rt::vu0::Y;
use ssx3_ee_rt::vu0::Z;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x0018_1ef0,
        cfe_state_char_select_update_rider_preview,
        "cFEStateCharSelect_UpdateRiderPreview",
    ),
    (
        0x0018_1bd0,
        cfe_state_char_select_update_attribute_bars,
        "cFEStateCharSelect_UpdateAttributeBars",
    ),
];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {}

/// `gp`-relative globals used here.
pub(crate) mod g {}

// ---------------------------------------------------------------------------
// Frontend states.

// ---------------------------------------------------------------------------
// Front-end states: activate / refresh / shutdown hooks.

// ---------------------------------------------------------------------------
// FE state helpers.

/// `cFEStateCharSelect` preview fields driven by the sticks.
mod select_preview {}

/// `void cFEStateCharSelect_UpdateRiderPreview(cFEStateCharSelect* self)`
/// (0x181ef0, the C++ `updateCharacter3DPos`): when the first human rider is
/// ready (state below 10, its animation counters set) and the preview flag is
/// on, builds the rider's preview rotation from the three axis-angle tables
/// (three `sincos`-style calls and quaternion multiplies on VU0), poses the
/// rider and its board, restarts its animation after a pose change and makes it
/// visible.
pub fn cfe_state_char_select_update_rider_preview(c: &mut Cpu) {
    guest(c, |c| {
        'b_181f5c: {
            c.cycles += 22;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x130));
            c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
            c.sq(22, (c.g[SP][0] as u32).wrapping_add(0xb0));
            c.sq(23, (c.g[SP][0] as u32).wrapping_add(0xa0));
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x110));
            c.g[S7][0] = c.g[A0][0];
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x100));
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0xf0));
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0xe0));
            c.sq(20, (c.g[SP][0] as u32).wrapping_add(0xd0));
            c.sq(21, (c.g[SP][0] as u32).wrapping_add(0xc0));
            c.sd((c.g[SP][0] as u32).wrapping_add(0x90), c.g[RA][0]);
            c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x120));
            c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x7c));
            c.g[A1][0] = c.lb((c.g[S7][0] as u32).wrapping_add(0x44));
            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0xb0));
            call_ptr(c, 0x001a0548, 0x00181f34)?;
            c.g[S6][0] = c.g[V0][0];
            c.g[V0][0] = c.lw(c.g[S6][0] as u32);
            c.g[V0][0] = (c.g[V0][0] < 0xau64) as u64;
            let t = c.g[V0][0] == 0u64;
            c.g[V1][0] = 0u64;
            if t {
                break 'b_181f5c;
            } else {
                c.cycles += 3;
                c.g[V0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0xcb8));
                let t = c.g[V0][0] == 0u64;
                if t {
                    break 'b_181f5c;
                } else {
                    c.cycles += 2;
                    c.g[V0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0xcb4));
                    c.g[V1][0] = (0u64 < c.g[V0][0]) as u64;
                    break 'b_181f5c;
                }
            }
        }
        'b_1821f4: {
            c.cycles += 2;
            let t = c.g[V1][0] == 0u64;
            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x110));
            if t {
                break 'b_1821f4;
            } else {
                c.cycles += 3;
                c.g[V0][0] = c.lw((c.g[S7][0] as u32).wrapping_add(0x80));
                let t = c.g[V0][0] == 0u64;
                c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x70));
                if t {
                    break 'b_1821f4;
                } else {
                    'b_1821b4: {
                        c.cycles += 132;
                        c.g[AT][0] = 0x3f800000;
                        c.mtc1(1, 3);
                        c.g[AT][0] = 0x43080000;
                        c.mtc1(1, 0);
                        c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x74));
                        c.g[AT][0] = 0xffffffffc37a0000;
                        c.mtc1(1, 1);
                        c.g[S0][0] = 0x500000;
                        c.g[AT][0] = 0xffffffffc2a40000;
                        c.mtc1(1, 2);
                        c.g[S1][0] = sx((c.g[S0][0] as u32).wrapping_sub(0xec0));
                        c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x30));
                        c.g[S2][0] = 0x500000;
                        c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x34));
                        c.g[S3][0] = sx((c.g[S2][0] as u32).wrapping_sub(0xeb0));
                        c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x38));
                        c.g[S4][0] = 0x500000;
                        c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x3c));
                        c.g[S5][0] = sx((c.g[S4][0] as u32).wrapping_sub(0xea0));
                        c.sw((c.g[SP][0] as u32).wrapping_add(0x20), 0u64);
                        c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x30));
                        c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x2c));
                        c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x10));
                        c.sq(2, c.g[SP][0] as u32);
                        c.sw((c.g[SP][0] as u32).wrapping_add(0x24), 0u64);
                        c.sw((c.g[SP][0] as u32).wrapping_add(0x28), 0u64);
                        c.lwc1(12, (c.g[SP][0] as u32).wrapping_add(0x20));
                        c.lwc1(20, (c.g[S7][0] as u32).wrapping_add(0x60));
                        call_ptr(c, 0x0031be50, 0x00181fe4)?;
                        c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x8));
                        c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x78));
                        c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x70));
                        c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x7c));
                        c.lwc1(2, (c.g[S0][0] as u32).wrapping_sub(0xec0));
                        c.lwc1(4, (c.g[S1][0] as u32).wrapping_add(0x4));
                        c.mul_s(1, 0, 1);
                        c.mul_s(2, 0, 2);
                        c.lwc1(3, (c.g[SP][0] as u32).wrapping_add(0x74));
                        c.mul_s(0, 0, 4);
                        c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x5c));
                        c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x58));
                        c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x50));
                        c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x54));
                        c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0x20));
                        c.lqc2(5, (c.g[SP][0] as u32).wrapping_add(0x50));
                        c.vu0().mul(0b1111, 7, 4, Src::Vec(5));
                        c.vu0().opmula(4, 5);
                        c.vu0().opmsub(6, 5, 4);
                        c.vu0().mula(0b1110, 4, Src::Bc(5, W));
                        c.vu0().madda(0b1110, 5, Src::Bc(4, W));
                        c.vu0().suba(0b0001, 7, Src::Bc(7, X));
                        c.vu0().msuba(0b0001, 0, Src::Bc(7, Y));
                        c.vu0().msub(0b0001, 8, 0, Src::Bc(7, Z));
                        c.vu0().madd(0b1110, 8, 6, Src::Bc(0, W));
                        c.sqc2(8, (c.g[SP][0] as u32).wrapping_add(0x60));
                        c.mtc1(0, 12);
                        c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x60));
                        c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x20));
                        c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x40));
                        call_ptr(c, 0x0031be50, 0x00182060)?;
                        c.lwc1(2, (c.g[S3][0] as u32).wrapping_add(0x8));
                        c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
                        c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x78));
                        c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x84));
                        c.lwc1(1, (c.g[S2][0] as u32).wrapping_sub(0xeb0));
                        c.g[AT][0] = 0x42c80000;
                        c.mtc1(1, 3);
                        c.mul_s(2, 0, 2);
                        c.lwc1(4, (c.g[S3][0] as u32).wrapping_add(0x4));
                        c.mul_s(1, 0, 1);
                        c.add_s(20, 20, 3);
                        c.lwc1(5, (c.g[GP][0] as u32).wrapping_sub(0x5a14));
                        c.mul_s(0, 0, 4);
                        c.lwc1(3, (c.g[SP][0] as u32).wrapping_add(0x7c));
                        c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x40));
                        c.mul_s(20, 20, 5);
                        c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x4c));
                        c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x44));
                        c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x48));
                        c.g[AT][0] = 0x3f000000;
                        c.mtc1(1, 12);
                        c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0x20));
                        c.lqc2(5, (c.g[SP][0] as u32).wrapping_add(0x40));
                        c.vu0().mul(0b1111, 7, 4, Src::Vec(5));
                        c.vu0().opmula(4, 5);
                        c.vu0().opmsub(6, 5, 4);
                        c.vu0().mula(0b1110, 4, Src::Bc(5, W));
                        c.vu0().madda(0b1110, 5, Src::Bc(4, W));
                        c.vu0().suba(0b0001, 7, Src::Bc(7, X));
                        c.vu0().msuba(0b0001, 0, Src::Bc(7, Y));
                        c.vu0().msub(0b0001, 8, 0, Src::Bc(7, Z));
                        c.vu0().madd(0b1110, 8, 6, Src::Bc(0, W));
                        c.sqc2(8, (c.g[SP][0] as u32).wrapping_add(0x50));
                        c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x50));
                        c.mul_s(12, 20, 12);
                        c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x20));
                        c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x30));
                        call_ptr(c, 0x0031be50, 0x001820f8)?;
                        c.lwc1(1, (c.g[S5][0] as u32).wrapping_add(0x8));
                        c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                        c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x80));
                        c.g[S1][0] = c.g[A1][0];
                        c.lwc1(3, (c.g[S4][0] as u32).wrapping_sub(0xea0));
                        c.g[A0][0] = c.g[S6][0];
                        c.lwc1(4, (c.g[S5][0] as u32).wrapping_add(0x4));
                        c.mul_s(1, 0, 1);
                        c.mul_s(3, 0, 3);
                        c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0x84));
                        c.mul_s(0, 0, 4);
                        c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x4c));
                        c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x48));
                        c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x40));
                        c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x44));
                        c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0x20));
                        c.lqc2(5, (c.g[SP][0] as u32).wrapping_add(0x40));
                        c.vu0().mul(0b1111, 7, 4, Src::Vec(5));
                        c.vu0().opmula(4, 5);
                        c.vu0().opmsub(6, 5, 4);
                        c.vu0().mula(0b1110, 4, Src::Bc(5, W));
                        c.vu0().madda(0b1110, 5, Src::Bc(4, W));
                        c.vu0().suba(0b0001, 7, Src::Bc(7, X));
                        c.vu0().msuba(0b0001, 0, Src::Bc(7, Y));
                        c.vu0().msub(0b0001, 8, 0, Src::Bc(7, Z));
                        c.vu0().madd(0b1110, 8, 6, Src::Bc(0, W));
                        c.sqc2(8, (c.g[SP][0] as u32).wrapping_add(0x50));
                        c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x50));
                        c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x20));
                        c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x30));
                        call_ptr(c, 0x0019f3e8, 0x00182174)?;
                        c.g[V0][0] = c.lw((c.g[S7][0] as u32).wrapping_add(0x54));
                        let t = c.g[V0][0] == 0u64;
                        if t {
                            break 'b_1821b4;
                        } else {
                            'b_1821b0: {
                                c.cycles += 3;
                                c.g[S0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0xc));
                                if c.g[S0][0] == 0u64 {
                                    c.sw((c.g[S6][0] as u32).wrapping_add(0xccc), 0u64);
                                    break 'b_1821b0;
                                } else {
                                    c.cycles += 9;
                                    c.g[A0][0] = c.g[S0][0];
                                    call_ptr(c, 0x00311a50, 0x00182194)?;
                                    c.g[AT][0] = 0xffffffffbf800000;
                                    c.mtc1(1, 12);
                                    c.g[A0][0] = c.g[S0][0];
                                    c.g[A1][0] = 0x1b2;
                                    c.g[A2][0] = 0u64;
                                    call_ptr(c, 0x003128e8, 0x001821ac)?;
                                    c.sw((c.g[S6][0] as u32).wrapping_add(0xccc), 0u64);
                                    break 'b_1821b0;
                                }
                            }
                            c.cycles += 1;
                            c.sw((c.g[S7][0] as u32).wrapping_add(0x54), 0u64);
                            break 'b_1821b4;
                        }
                    }
                    c.cycles += 16;
                    c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0x5a10));
                    c.g[A1][0] = c.g[S1][0];
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 0);
                    c.g[A0][0] = c.g[S6][0];
                    c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x34));
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x3c));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x30), 0u64);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x38), 0u64);
                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x10));
                    call_ptr(c, 0x0019f548, 0x001821e4)?;
                    c.g[A0][0] = c.g[S6][0];
                    c.g[A1][0] = 0x1;
                    call_ptr(c, 0x0019e538, 0x001821f0)?;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x110));
                    break 'b_1821f4;
                }
            }
        }
        c.cycles += 11;
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x100));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0xf0));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0xe0));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0xd0));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0xc0));
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0xb0));
        c.lq(23, (c.g[SP][0] as u32).wrapping_add(0xa0));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x90));
        c.lwc1(20, (c.g[SP][0] as u32).wrapping_add(0x120));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x130));
        c.pc = t;
        Ok(())
    });
}

/// `void cFEStateCharSelect::UpdateAttributeBars(self, rider, char)`
/// (0x181bd0): reads the seven human-rider stats (accel, edging, speed, spin,
/// stability, toughness, trick) from the BE stat interface, writes each into
/// its text field (`sprintf` + `cUIText_setAsciiString`, `"%.1f"` of
/// stat * 0.2) and progress bar (value 55 into `+0x80`, then `setValue`), then
/// the overall rating (sum rounded down to a multiple of 5, / 7) and sets the
/// human character on the rider manager.
pub fn cfe_state_char_select_update_attribute_bars(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 84;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x170));
        c.g[A1][0] = sx((c.g[A1][0] as u32) << 24);
        c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x110));
        c.g[A2][0] = sx((c.g[A2][0] as u32) << 24);
        c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x100));
        c.g[V1][0] = 0x460000;
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x150));
        c.g[S5][0] = sx(((c.g[A1][0] as u32) as i32 >> 24) as u32);
        c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x120));
        c.g[S4][0] = sx(((c.g[A2][0] as u32) as i32 >> 24) as u32);
        c.sq(22, (c.g[SP][0] as u32).wrapping_add(0xf0));
        c.g[V0][0] = 0x4a0000;
        c.sq(23, (c.g[SP][0] as u32).wrapping_add(0xe0));
        c.g[S6][0] = 0u64;
        c.sq(30, (c.g[SP][0] as u32).wrapping_add(0xd0));
        c.g[S7][0] = 0u64;
        c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x160));
        c.sw((c.g[SP][0] as u32).wrapping_add(0xb0), c.g[A0][0]);
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x140));
        c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x130));
        c.sd((c.g[SP][0] as u32).wrapping_add(0xc0), c.g[RA][0]);
        c.g[A3][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x2920));
        c.ldl(4, (c.g[A3][0] as u32).wrapping_add(0x7));
        c.ldr(4, c.g[A3][0] as u32);
        c.g[A1][0] = c.lb((c.g[A3][0] as u32).wrapping_add(0x8));
        c.sdl(4, (c.g[SP][0] as u32).wrapping_add(0x7));
        c.sdr(4, c.g[SP][0] as u32);
        c.sb((c.g[SP][0] as u32).wrapping_add(0x8), c.g[A1][0]);
        c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x14));
        c.g[A3][0] = sx((c.g[V0][0] as u32).wrapping_add(0x13a8));
        c.lwl(8, (c.g[A3][0] as u32).wrapping_add(0x3));
        c.lwr(8, c.g[A3][0] as u32);
        c.swl(8, (c.g[SP][0] as u32).wrapping_add(0x13));
        c.swr(8, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[A2][0] = 0x4;
        c.g[A1][0] = 0u64;
        call_ptr(c, 0x00416210, 0x00181c64)?;
        c.lwc1(20, (c.g[GP][0] as u32).wrapping_sub(0x5a1c));
        call_ptr(c, 0x0014dc80, 0x00181c70)?;
        c.g[A0][0] = c.g[V0][0];
        c.g[A1][0] = 0x3;
        call_ptr(c, 0x0014dd58, 0x00181c7c)?;
        c.g[S0][0] = c.g[V0][0];
        c.g[A1][0] = c.g[S5][0];
        c.g[A0][0] = c.g[S0][0];
        c.g[A2][0] = c.g[S4][0];
        call_ptr(c, 0x00148bc8, 0x00181c90)?;
        c.sw((c.g[SP][0] as u32).wrapping_add(0x90), c.g[V0][0]);
        c.g[A0][0] = c.g[S0][0];
        c.g[A1][0] = c.g[S5][0];
        c.g[A2][0] = c.g[S4][0];
        call_ptr(c, 0x00148c68, 0x00181ca4)?;
        c.sw((c.g[SP][0] as u32).wrapping_add(0x94), c.g[V0][0]);
        c.g[A0][0] = c.g[S0][0];
        c.g[A1][0] = c.g[S5][0];
        c.g[A2][0] = c.g[S4][0];
        call_ptr(c, 0x00148b78, 0x00181cb8)?;
        c.sw((c.g[SP][0] as u32).wrapping_add(0x98), c.g[V0][0]);
        c.g[A0][0] = c.g[S0][0];
        c.g[A1][0] = c.g[S5][0];
        c.g[A2][0] = c.g[S4][0];
        call_ptr(c, 0x00148cb8, 0x00181ccc)?;
        c.sw((c.g[SP][0] as u32).wrapping_add(0x9c), c.g[V0][0]);
        c.g[A0][0] = c.g[S0][0];
        c.g[A1][0] = c.g[S5][0];
        c.g[A2][0] = c.g[S4][0];
        call_ptr(c, 0x00148d58, 0x00181ce0)?;
        c.sw((c.g[SP][0] as u32).wrapping_add(0xa0), c.g[V0][0]);
        c.g[A0][0] = c.g[S0][0];
        c.g[A1][0] = c.g[S5][0];
        c.g[A2][0] = c.g[S4][0];
        call_ptr(c, 0x00148d08, 0x00181cf4)?;
        c.sw((c.g[SP][0] as u32).wrapping_add(0xa4), c.g[V0][0]);
        c.g[A0][0] = c.g[S0][0];
        c.g[A1][0] = c.g[S5][0];
        c.g[A2][0] = c.g[S4][0];
        call_ptr(c, 0x00148c18, 0x00181d08)?;
        c.g[T0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
        c.sw((c.g[SP][0] as u32).wrapping_add(0xa8), c.g[V0][0]);
        c.sw((c.g[SP][0] as u32).wrapping_add(0xb4), c.g[T0][0]);
        c.g[FP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[S3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
        'l_181d20: loop {
            'b_181ddc: {
                c.cycles += 18;
                c.g[S0][0] = sx((c.g[S6][0] as u32).wrapping_add(0x30));
                c.g[A0][0] = c.g[SP][0];
                c.sb((c.g[SP][0] as u32).wrapping_add(0x7), c.g[S0][0]);
                call_ptr(c, 0x00317670, 0x00181d30)?;
                c.g[T1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xb0));
                c.g[A1][0] = c.g[V0][0];
                c.g[A0][0] = c.lw((c.g[T1][0] as u32).wrapping_add(0x40));
                call_ptr(c, 0x0039d860, 0x00181d40)?;
                c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xb4));
                c.g[S1][0] = c.g[V0][0];
                c.sb((c.g[SP][0] as u32).wrapping_add(0x10), c.g[S0][0]);
                call_ptr(c, 0x00317670, 0x00181d50)?;
                c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xb0));
                c.g[A1][0] = c.g[V0][0];
                c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x40));
                call_ptr(c, 0x0039d860, 0x00181d60)?;
                let t = c.g[S1][0] == 0u64;
                c.g[S2][0] = c.g[V0][0];
                if t {
                    break 'b_181ddc;
                } else {
                    c.cycles += 2;
                    let t = c.g[S2][0] == 0u64;
                    c.g[A0][0] = 0xffffffffffffffff;
                    if t {
                        break 'b_181ddc;
                    } else {
                        c.cycles += 27;
                        c.g[V1][0] = c.lw(c.g[S3][0] as u32);
                        c.g[S0][0] = 0u64;
                        c.mtc1(3, 12);
                        c.cvt_s_w(12, 12);
                        c.g[V0][0] = ((c.g[A0][0] as i64) < (c.g[V1][0] as i64)) as u64;
                        if c.g[V0][0] != 0 {
                            c.g[S0][0] = c.g[V1][0];
                        }
                        c.g[S7][0] = sx((c.g[S7][0] as u32).wrapping_add(c.g[V1][0] as u32));
                        c.mul_s(12, 12, 20);
                        call_ptr(c, 0x00413af8, 0x00181d94)?;
                        c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                        c.g[A1][0] = sx((c.g[GP][0] as u32).wrapping_sub(0x1d40));
                        c.g[A2][0] = c.g[V0][0];
                        call_ptr(c, 0x00417828, 0x00181da4)?;
                        c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                        c.g[A1][0] = 0x1;
                        c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x48));
                        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4c));
                        let t = c.g[V0][0] as u32;
                        c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                        call_ptr(c, t, 0x00181dbc)?;
                        c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                        c.g[A0][0] = c.g[S1][0];
                        call_ptr(c, 0x003a0c50, 0x00181dc8)?;
                        c.g[A1][0] = 0x37;
                        c.g[A0][0] = c.g[S2][0];
                        c.sw((c.g[S2][0] as u32).wrapping_add(0x80), c.g[A1][0]);
                        c.g[A1][0] = c.g[S0][0];
                        call_ptr(c, 0x0039c428, 0x00181ddc)?;
                        break 'b_181ddc;
                    }
                }
            }
            c.cycles += 4;
            c.g[S6][0] = sx((c.g[S6][0] as u32).wrapping_add(0x1));
            c.g[V0][0] = ((c.g[S6][0] as i64) < 7i64) as u64;
            let t = c.g[V0][0] != 0u64;
            c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x4));
            if t {
                if event_due(c) {
                    deliver_event_here(c, 0x00181d20);
                }
                continue 'l_181d20;
            } else {
                'b_181e04: {
                    c.cycles += 6;
                    c.g[V0][0] = 0x5;
                    c.g[A0][0] = 0x460000;
                    c.div(0, 23, 2);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x2910));
                    if c.g[V0][0] == 0u64 {
                        break 'b_181e04;
                    } else {
                        break 'b_181e04;
                    }
                }
                'b_181e90: {
                    c.cycles += 35;
                    c.g[S0][0] = 0x4a0000;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x13b8));
                    c.g[V1][0] = c.hi[0];
                    c.g[S7][0] = sx((c.g[S7][0] as u32).wrapping_sub(c.g[V1][0] as u32));
                    call_ptr(c, 0x00317670, 0x00181e18)?;
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xb0));
                    c.g[A1][0] = c.g[V0][0];
                    c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x40));
                    call_ptr(c, 0x0039d860, 0x00181e28)?;
                    c.mtc1(23, 0);
                    c.cvt_s_w(0, 0);
                    c.lwc1(12, (c.g[GP][0] as u32).wrapping_sub(0x5a18));
                    c.g[S1][0] = c.g[V0][0];
                    c.mul_s(12, 0, 12);
                    call_ptr(c, 0x00413af8, 0x00181e40)?;
                    c.g[A2][0] = c.g[V0][0];
                    c.g[A1][0] = sx((c.g[GP][0] as u32).wrapping_sub(0x1d40));
                    c.g[A0][0] = c.g[FP][0];
                    call_ptr(c, 0x00417828, 0x00181e50)?;
                    c.g[A1][0] = c.g[FP][0];
                    c.g[A0][0] = c.g[S1][0];
                    call_ptr(c, 0x003a0c50, 0x00181e5c)?;
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x00317670, 0x00181e64)?;
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xb0));
                    c.g[A0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x40));
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x00181e74)?;
                    c.g[A2][0] = 0x7;
                    c.g[V1][0] = 0x37;
                    c.div(0, 23, 6);
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x80), c.g[V1][0]);
                    c.g[A0][0] = c.g[V0][0];
                    if c.g[A2][0] == 0u64 {
                        break 'b_181e90;
                    } else {
                        break 'b_181e90;
                    }
                }
                c.cycles += 23;
                c.g[A1][0] = c.lo[0];
                call_ptr(c, 0x0039c428, 0x00181e9c)?;
                c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                c.g[A1][0] = c.g[S5][0];
                c.g[A2][0] = c.g[S4][0];
                c.g[A3][0] = 0u64;
                c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x7c));
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0xb0));
                call_ptr(c, 0x001a0508, 0x00181eb8)?;
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x150));
                c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x140));
                c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x130));
                c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x120));
                c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x110));
                c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x100));
                c.lq(22, (c.g[SP][0] as u32).wrapping_add(0xf0));
                c.lq(23, (c.g[SP][0] as u32).wrapping_add(0xe0));
                c.lq(30, (c.g[SP][0] as u32).wrapping_add(0xd0));
                c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0xc0));
                c.lwc1(20, (c.g[SP][0] as u32).wrapping_add(0x160));
                let t = c.g[RA][0] as u32;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x170));
                c.pc = t;
                return Ok(());
            }
        }
    });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) use crate::game::main::loadscreens::tests::oc736_install_fakes;
    pub(crate) use crate::game::sound::bankmanager::tests::oc762_install_fakes;

    use crate::difftest::fill;

    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    use ssx3_ee as ee;

    // -----------------------------------------------------------------
    // Frontend states.

    // ---------------------------------------------------- front-end states

    // ------------------------------------------------------------ stick input

    use crate::difftest::fakes::covered;

    use crate::difftest::fakes;
    use crate::difftest::put_words;

    pub(crate) use crate::game::main::loadscreens::tests::oc736_fixture;
    pub(crate) use crate::game::main::loadscreens::tests::oc736_force;

    pub(crate) use crate::game::main::loadscreens::tests::FX_OBJ;
    pub(crate) use crate::game::main::loadscreens::tests::FX_SELF;

    pub(crate) const FX_RIDER: u32 = DATA + 0x27_0000;

    /// `cFEStateCharSelect_UpdateRiderPreview`: the rider not ready (state
    /// 10 and up, no animation counters), ready with and without the pose
    /// change flag (`+0x54`), with and without the rider's animation object
    /// (`+0xc`), with the preview flag clear.
    #[test]
    fn cfe_state_char_select_update_rider_preview_matches() {
        oc736_install_fakes();
        fakes::covered(
            ee::s02::f_00181ef0__generated,
            cfe_state_char_select_update_rider_preview,
            250,
            &|c, seed| {
                let mut r = oc736_fixture(c, seed, 0x0018_1ef0, 10);
                oc736_force(c, 0x001a_0548, FX_RIDER);
                // The rider: state, animation counters, animation object.
                c.bus
                    .write32(FX_RIDER, if seed % 5 == 0 { 12 } else { seed % 10 });
                c.bus
                    .write32(FX_RIDER + 0xcb8, if (seed / 5) % 3 == 0 { 0 } else { 1 });
                c.bus
                    .write32(FX_RIDER + 0xcb4, if (seed / 15) % 3 == 0 { 0 } else { 5 });
                c.bus
                    .write32(FX_RIDER + 0xc, if (seed / 3) % 2 == 0 { 0 } else { FX_OBJ });
                // The state object: rider index, pose flag, angle, preview flag.
                c.bus.write8(FX_SELF + 0x44, seed as u8);
                c.bus.write32(FX_SELF + 0x54, seed % 2);
                c.bus.write32(FX_SELF + 0x60, r.f32(3.0));
                c.bus
                    .write32(FX_SELF + 0x80, if (seed / 2) % 4 == 0 { 0 } else { 1 });
                // The axis tables (three vec3 + w at 0x4ff140) and two
                // gp-relative scale floats.
                let table: Vec<u32> = (0..12).map(|_| r.f32(3.0)).collect();
                put_words(c, 0x004f_f140, &table);
                c.bus.write32(GAME_GP.wrapping_sub(0x5a14), r.f32(3.0));
                c.bus.write32(GAME_GP.wrapping_sub(0x5a10), r.f32(3.0));
                c.g[A0][0] = sx(FX_SELF);
                c.pc = 0x0018_1ef0;
            },
        );
    }

    pub(crate) use crate::game::worldpainter::worldpainterman::tests::oc762_machine;

    /// Forced results: 16 words per callee (one per call of that callee).
    pub(crate) const OC762_FORCE: u32 = DATA + 0x30_0000;

    pub(crate) fn oc762_id(addr: u32) -> u32 {
        (addr >> 2) & 0xffff
    }

    /// Make the `nth` call (from 0) of the callee at `addr` return `v` in `v0`
    /// (any value, 0 included; stored +3 so 0 means "not forced").
    pub(crate) fn oc762_force(c: &mut Cpu, addr: u32, nth: u32, v: u32) {
        c.bus.write32(
            OC762_FORCE + oc762_id(addr) * 0x40 + nth * 4,
            v.wrapping_add(3),
        );
    }

    /// Fixture objects, clear of the fake log and of the pointers the fakes
    /// return (DATA..DATA+0x40000).
    pub(crate) const FX_SELF_2: u32 = DATA + 0x21_0000;

    /// `cFEStateCharSelect_UpdateAttributeBars`: stats from the (forced)
    /// accessors (negative, zero, small, large); per iteration the two UI
    /// lookups answer zero or a pointer (forced), so the text/bar update is
    /// skipped or done; fakes unwind at any call.
    #[test]
    fn cfe_state_char_select_update_attribute_bars_matches() {
        oc762_install_fakes();
        covered(
            ssx3_ee::s02::f_00181bd0__generated,
            cfe_state_char_select_update_attribute_bars,
            300,
            &|c, seed| {
                let mut r = oc762_machine(c, seed, 0x0018_1bd0, 30);
                fill(c, &mut r, FX_SELF_2, 0x40);
                let stats = [-5i32, 0, 7, 40, 99, 130];
                for (k, a) in [
                    0x0014_8bc8u32,
                    0x0014_8c68,
                    0x0014_8b78,
                    0x0014_8cb8,
                    0x0014_8d58,
                    0x0014_8d08,
                    0x0014_8c18,
                ]
                .into_iter()
                .enumerate()
                {
                    let v = stats[((seed as usize) / 2 + k * 3) % 6];
                    oc762_force(c, a, 0, v as u32);
                }
                for nth in 0..14u32 {
                    if r.next_u32() % 4 == 0 {
                        oc762_force(c, 0x0039_d860, nth, 0);
                    }
                }
                c.g[A0][0] = sx(FX_SELF_2);
            },
        );
    }

    pub(crate) const OC800_ENG: u32 = DATA + 0x2b_0000;
}
