//! `src/animation/animmodel.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;
use crate::call::Callee;
use crate::call::Frame;
use crate::events::deliver_event_here;
use crate::events::event_due;
use ssx3_ee as ee;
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
        0x0030_f2b0,
        rider_model_blend_anim_pose,
        "RiderModel_BlendAnimPose",
    ),
    (0x0030_dbd0, rider_model_setup, "RiderModel_Setup"),
];

// ---------------------------------------------------------------- AnimSequence

/// Direct-call targets of the animation functions (shard s10).
pub(crate) mod anim_callee {}

// ---------------------------------------------------------------- AnimDataBase

/// `AnimDataBase` fields and the global channel caches.
pub(crate) mod adb {}

/// `AnimDataBase_EvalChanCurves` entry points and jump tables.
pub(crate) mod eval {}

/// The game's render-context singleton (`gp+0x2a90`, `D_004A5B80`): its
/// vtable (`+0x10d8`), the render-state stack pointer (`+0xe84`) and the
/// texture-id table (`+0xf50`).
#[allow(dead_code)]
pub(crate) mod ctx {}

/// `RiderModel` (an `sAnimModel`): the two bone tables, the parts array and
/// the per-part LOD info.
#[allow(dead_code)]
pub(crate) mod model {}

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Rider models.

// ---------------------------------------------------------------------------
// Container / animation helpers.

pub(crate) const EA_MEM_FREE_ADDR: u32 = 0x0031_7e98;

// ---------------------------------------------------------------------------
// AnimDataBase.

// ---------------------------------------------------------------------------
// ADF data source and animation combo.

// ---------------------------------------------------------------------------
// RiderModel_Render / RiderModel_RenderShadow.

// ---------------------------------------------------------------------------
// RiderModel_LoadState.

pub fn rider_model_blend_anim_pose(c: &mut Cpu) {
    guest(c, |c| {
        let frame = Frame::open(c, 0x4e00);
        'b_30f690: {
            c.cycles += 42;
            c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0xd08));
            frame.save(c, 21, 0x4d90);
            c.sw(frame.at(c, 0x4c84), c.g[A2][0]);
            c.g[S5][0] = c.g[A0][0];
            c.sw(frame.at(c, 0x4c80), c.g[A1][0]);
            c.g[A0][0] = sx(frame.at(c, 0x620));
            frame.save(c, 23, 0x4d70);
            c.g[A1][0] = 0u64;
            c.sw(frame.at(c, 0x4c8c), c.g[V0][0]);
            c.g[A2][0] = 0x100;
            frame.save(c, 16, 0x4de0);
            c.g[S7][0] = 0u64;
            frame.save(c, 17, 0x4dd0);
            frame.save(c, 18, 0x4dc0);
            frame.save(c, 19, 0x4db0);
            frame.save(c, 20, 0x4da0);
            frame.save(c, 22, 0x4d80);
            frame.save(c, 30, 0x4d60);
            frame.save_ra(c, 0x4d50);
            frame.save_fpr(c, 20, 0x4df0);
            c.g[RA][0] = sx(0x0030f30c);
            c.sw(frame.at(c, 0x4c88), c.g[A3][0]);
            call_ptr(c, 0x003e6448, 0x0030f30c)?;
            c.g[V1][0] = 0x1;
            c.g[A0][0] = sx(frame.at(c, 0x720));
            c.sw(frame.at(c, 0x4c90), c.g[V1][0]);
            c.g[A1][0] = 0u64;
            c.g[RA][0] = sx(0x0030f324);
            c.g[A2][0] = 0x100;
            call_ptr(c, 0x003e6448, 0x0030f324)?;
            c.g[A0][0] = sx(frame.at(c, 0x820));
            c.g[A2][0] = 0x20;
            c.g[RA][0] = sx(0x0030f334);
            c.g[A1][0] = 0u64;
            call_ptr(c, 0x003e6448, 0x0030f334)?;
            c.g[V0][0] = 0xffffffffffffffff;
            c.sw(frame.at(c, 0x948), 0u64);
            c.sd(frame.at(c, 0x840), c.g[V0][0]);
            c.sw(frame.at(c, 0x94c), 0u64);
            c.g[A0][0] = c.lw(frame.at(c, 0x4c84));
            c.g[A2][0] = c.lw(frame.at(c, 0x4c80));
            c.g[A0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x8));
            let t = (c.g[A2][0] as i64) <= 0;
            c.sw(frame.at(c, 0x4c94), c.g[A0][0]);
            if t {
                break 'b_30f690;
            } else {
                c.cycles += 6;
                c.g[V0][0] = sx(frame.at(c, 0x848));
                c.lwc1(20, (c.g[GP][0] as u32).wrapping_sub(0x323c));
                c.sw(frame.at(c, 0x4ca8), c.g[V0][0]);
                c.g[T7][0] = 0x110;
                c.g[T6][0] = 0x110;
                c.g[V1][0] = c.lw(frame.at(c, 0x4c84));
                'l_30f370: loop {
                    'b_30f680: {
                        'b_30f67c: {
                            'b_30f3cc: {
                                c.cycles += 8;
                                c.g[V0][0] = 0x50;
                                c.lo[0] = c.g[V1][0];
                                c.madd(0, 11, 23, 2);
                                c.lwc1(0, (c.g[T3][0] as u32).wrapping_add(0xc));
                                c.c_lt_s(0, 20);
                                let t = !c.fcc();
                                c.g[A0][0] = c.lw(frame.at(c, 0x4c90));
                                if t {
                                    break 'b_30f3cc;
                                } else {
                                    c.cycles += 2;
                                    let t = (c.g[A0][0] as i64) <= 0;
                                    c.g[T9][0] = sx((c.g[S7][0] as u32).wrapping_add(0x1));
                                    if t {
                                        break 'b_30f67c;
                                    } else {
                                        c.cycles += 4;
                                        c.g[A2][0] = c.lw(frame.at(c, 0x4ca8));
                                        c.g[V0][0] = sx((c.g[S7][0] as u32) << 2);
                                        c.g[V1][0] = c.g[A0][0];
                                        c.g[V0][0] =
                                            sx((c.g[V0][0] as u32).wrapping_add(c.g[A2][0] as u32));
                                        'l_30f3a8: loop {
                                            c.cycles += 7;
                                            c.sw(c.g[V0][0] as u32, 0u64);
                                            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x1));
                                            let t = c.g[V1][0] != 0u64;
                                            c.g[V0][0] =
                                                sx((c.g[V0][0] as u32).wrapping_add(0x110));
                                            if t {
                                                if event_due(c) {
                                                    deliver_event_here(c, 0x0030f3a8);
                                                }
                                                continue 'l_30f3a8;
                                            } else {
                                                c.cycles += 2;
                                                let t = true;
                                                c.g[V1][0] = c.lw(frame.at(c, 0x4c80));
                                                if t {
                                                    break 'b_30f680;
                                                } else {
                                                    break 'b_30f3cc;
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            'b_30f438: {
                                c.cycles += 5;
                                c.g[V0][0] = c.lw((c.g[T3][0] as u32).wrapping_add(0x8));
                                c.g[V1][0] = c.lw(frame.at(c, 0x4c94));
                                c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[V1][0] as i64)) as u64;
                                let t = c.g[V0][0] == 0u64;
                                c.g[T9][0] = sx((c.g[S7][0] as u32).wrapping_add(0x1));
                                if t {
                                    break 'b_30f438;
                                } else {
                                    'b_30f430: {
                                        c.cycles += 3;
                                        c.g[A0][0] = c.lw(frame.at(c, 0x4c90));
                                        let t = (c.g[A0][0] as i64) <= 0;
                                        c.g[V0][0] = sx(frame.at(c, 0x840));
                                        if t {
                                            break 'b_30f430;
                                        } else {
                                            c.cycles += 3;
                                            c.g[AT][0] = 0x3f800000;
                                            c.mtc1(1, 3);
                                            c.g[V1][0] = c.g[A0][0];
                                            'l_30f3f8: loop {
                                                'b_30f420: {
                                                    c.cycles += 9;
                                                    c.lwc1(
                                                        0,
                                                        (c.g[V0][0] as u32).wrapping_add(0x108),
                                                    );
                                                    c.lwc1(
                                                        2,
                                                        (c.g[V0][0] as u32).wrapping_add(0x10c),
                                                    );
                                                    c.sub_s(1, 3, 0);
                                                    c.mul_s(1, 1, 2);
                                                    c.add_s(0, 0, 1);
                                                    c.c_lt_s(3, 0);
                                                    let t = !c.fcc();
                                                    c.swc1(
                                                        0,
                                                        (c.g[V0][0] as u32).wrapping_add(0x108),
                                                    );
                                                    if t {
                                                        break 'b_30f420;
                                                    } else {
                                                        c.cycles += 1;
                                                        c.swc1(
                                                            3,
                                                            (c.g[V0][0] as u32).wrapping_add(0x108),
                                                        );
                                                        break 'b_30f420;
                                                    }
                                                }
                                                c.cycles += 4;
                                                c.sw((c.g[V0][0] as u32).wrapping_add(0x10c), 0u64);
                                                c.g[V1][0] =
                                                    sx((c.g[V1][0] as u32).wrapping_sub(0x1));
                                                let t = c.g[V1][0] != 0u64;
                                                c.g[V0][0] =
                                                    sx((c.g[V0][0] as u32).wrapping_add(0x110));
                                                if t {
                                                    if event_due(c) {
                                                        deliver_event_here(c, 0x0030f3f8);
                                                    }
                                                    continue 'l_30f3f8;
                                                } else {
                                                    break 'b_30f430;
                                                }
                                            }
                                        }
                                    }
                                    c.cycles += 2;
                                    c.g[A2][0] = c.lw((c.g[T3][0] as u32).wrapping_add(0x8));
                                    c.sw(frame.at(c, 0x4c94), c.g[A2][0]);
                                    break 'b_30f438;
                                }
                            }
                            'b_30f4e4: {
                                c.cycles += 16;
                                c.g[A0][0] = c.lw(c.g[T3][0] as u32);
                                c.g[V0][0] = 0x14;
                                c.g[A2][0] = c.lw(frame.at(c, 0x4c8c));
                                c.g[T1][0] = 0u64;
                                c.g[V1][0] = c.g[A0][0] & 0xff;
                                c.g[T5][0] = c.ld((c.g[S5][0] as u32).wrapping_add(0x150));
                                c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                                c.g[A0][0] = sx((c.g[A0][0] as u32) >> 8);
                                c.g[V1][0] =
                                    sx((c.g[A2][0] as u32).wrapping_add(c.g[V1][0] as u32));
                                c.mult(0, 4, 4, 2);
                                c.g[V1][0] = c.lw(c.g[V1][0] as u32);
                                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));
                                c.g[A0][0] =
                                    sx((c.g[A0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                c.g[A1][0] = c.lhu((c.g[A0][0] as u32).wrapping_add(0x8));
                                let t = c.g[A1][0] == 0u64;
                                c.g[T2][0] = c.ld((c.g[T3][0] as u32).wrapping_add(0x10));
                                if t {
                                    break 'b_30f4e4;
                                } else {
                                    c.cycles += 10;
                                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x4));
                                    c.g[A2][0] = c.g[A1][0];
                                    c.g[V1][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xc));
                                    c.g[T4][0] = 0x58;
                                    c.g[A0][0] = c.lhu((c.g[A0][0] as u32).wrapping_add(0xa));
                                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 3);
                                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x4));
                                    c.g[T0][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x14));
                                    c.g[A3][0] = sx((c.g[A0][0] as u32) << 3);
                                    c.g[A1][0] =
                                        sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                                    'l_30f4a0: loop {
                                        'b_30f4dc: {
                                            c.cycles += 4;
                                            c.g[A0][0] = c.lbu(c.g[A1][0] as u32);
                                            c.g[V0][0] =
                                                ((c.g[T0][0] as i64) < (c.g[A0][0] as i64)) as u64;
                                            if c.g[V0][0] != 0u64 {
                                                c.g[A2][0] =
                                                    sx((c.g[A2][0] as u32).wrapping_sub(0x1));
                                                break 'b_30f4dc;
                                            } else {
                                                'b_30f4d8: {
                                                    c.cycles += 6;
                                                    c.g[V1][0] = c
                                                        .lw((c.g[S5][0] as u32).wrapping_add(0x1c));
                                                    c.g[V0][0] = sx((c.g[A0][0] as u32) << 2);
                                                    c.g[V0][0] = sx((c.g[V0][0] as u32)
                                                        .wrapping_add(c.g[V1][0] as u32));
                                                    c.g[V0][0] = c.lw(c.g[V0][0] as u32);
                                                    let t = (c.g[V0][0] as i64) < 0;
                                                    c.mult(0, 4, 2, 12);
                                                    if t {
                                                        break 'b_30f4d8;
                                                    } else {
                                                        c.cycles += 4;
                                                        c.g[V0][0] = c
                                                            .lw((c.g[S5][0] as u32)
                                                                .wrapping_add(0xc));
                                                        c.g[V0][0] = sx((c.g[V0][0] as u32)
                                                            .wrapping_add(c.g[A0][0] as u32));
                                                        c.g[V1][0] = c
                                                            .ld((c.g[V0][0] as u32)
                                                                .wrapping_add(0x10));
                                                        c.g[T1][0] = c.g[T1][0] | c.g[V1][0];
                                                        break 'b_30f4d8;
                                                    }
                                                }
                                                c.cycles += 1;
                                                c.g[A2][0] =
                                                    sx((c.g[A2][0] as u32).wrapping_sub(0x1));
                                                break 'b_30f4dc;
                                            }
                                        }
                                        c.cycles += 2;
                                        let t = c.g[A2][0] != 0u64;
                                        c.g[A1][0] =
                                            sx((c.g[A1][0] as u32).wrapping_add(c.g[A3][0] as u32));
                                        if t {
                                            if event_due(c) {
                                                deliver_event_here(c, 0x0030f4a0);
                                            }
                                            continue 'l_30f4a0;
                                        } else {
                                            break 'b_30f4e4;
                                        }
                                    }
                                }
                            }
                            'b_30f4fc: {
                                c.cycles += 4;
                                c.g[T1][0] = c.g[T1][0] & c.g[T5][0];
                                c.g[V0][0] = c.lw(frame.at(c, 0x4c88));
                                let t = c.g[V0][0] == 0u64;
                                c.g[T1][0] = c.g[T1][0] & c.g[T2][0];
                                if t {
                                    break 'b_30f4fc;
                                } else {
                                    c.cycles += 2;
                                    c.g[V0][0] = c.ld((c.g[S5][0] as u32).wrapping_add(0x158));
                                    c.g[T1][0] = c.g[T1][0] & c.g[V0][0];
                                    break 'b_30f4fc;
                                }
                            }
                            c.cycles += 3;
                            c.g[V1][0] = c.lw(frame.at(c, 0x4c90));
                            let t = (c.g[V1][0] as i64) <= 0;
                            c.g[A0][0] = 0x110;
                            if t {
                                break 'b_30f67c;
                            } else {
                                c.cycles += 10;
                                c.g[FP][0] = sx(frame.at(c, 0x840));
                                c.mult(0, 7, 3, 4);
                                c.g[A2][0] = c.lw(frame.at(c, 0x4ca8));
                                c.g[S0][0] = c.g[FP][0];
                                c.g[T0][0] = sx(frame.at(c, 0x848));
                                c.g[T4][0] = c.g[T0][0];
                                c.g[T2][0] = 0u64;
                                c.g[FP][0] =
                                    sx((c.g[A2][0] as u32).wrapping_add(c.g[T6][0] as u32));
                                c.g[S1][0] =
                                    sx((c.g[S0][0] as u32).wrapping_add(c.g[T7][0] as u32));
                                c.g[S6][0] = c.g[V1][0];
                                'l_30f530: loop {
                                    'b_30f668: {
                                        'b_30f55c: {
                                            c.cycles += 5;
                                            c.g[V0][0] = c.ld(c.g[S0][0] as u32);
                                            c.g[V1][0] = !(0u64 | c.g[T1][0]);
                                            c.g[S2][0] = c.g[V0][0] & c.g[T1][0];
                                            let t = c.g[S2][0] != 0u64;
                                            c.g[V1][0] = c.g[V0][0] & c.g[V1][0];
                                            if t {
                                                break 'b_30f55c;
                                            } else {
                                                c.cycles += 6;
                                                c.g[V0][0] = sx((c.g[S7][0] as u32) << 2);
                                                c.sd(c.g[S0][0] as u32, c.g[V1][0]);
                                                c.g[V0][0] = sx((c.g[V0][0] as u32)
                                                    .wrapping_add(c.g[T2][0] as u32));
                                                c.g[V0][0] = sx((c.g[T0][0] as u32)
                                                    .wrapping_add(c.g[V0][0] as u32));
                                                let t = true;
                                                c.sw(c.g[V0][0] as u32, 0u64);
                                                if t {
                                                    break 'b_30f668;
                                                } else {
                                                    break 'b_30f55c;
                                                }
                                            }
                                        }
                                        'b_30f604: {
                                            c.cycles += 3;
                                            c.g[S4][0] = sx((c.g[S7][0] as u32) << 2);
                                            let t = c.g[V1][0] == 0u64;
                                            c.g[S3][0] = sx(frame.at(c, 0x848));
                                            if t {
                                                break 'b_30f604;
                                            } else {
                                                'b_30f5e4: {
                                                    c.cycles += 9;
                                                    c.sd(c.g[S1][0] as u32, c.g[V1][0]);
                                                    c.g[V0][0] = sx((c.g[S4][0] as u32)
                                                        .wrapping_add(c.g[A3][0] as u32));
                                                    c.g[V0][0] = sx((c.g[T0][0] as u32)
                                                        .wrapping_add(c.g[V0][0] as u32));
                                                    c.lwc1(
                                                        0,
                                                        (c.g[S0][0] as u32).wrapping_add(0x108),
                                                    );
                                                    c.swc1(
                                                        0,
                                                        (c.g[S1][0] as u32).wrapping_add(0x108),
                                                    );
                                                    c.lwc1(
                                                        1,
                                                        (c.g[S0][0] as u32).wrapping_add(0x10c),
                                                    );
                                                    c.swc1(
                                                        1,
                                                        (c.g[S1][0] as u32).wrapping_add(0x10c),
                                                    );
                                                    let t = c.g[S7][0] == 0u64;
                                                    c.sw(c.g[V0][0] as u32, 0u64);
                                                    if t {
                                                        break 'b_30f5e4;
                                                    } else {
                                                        c.cycles += 22;
                                                        c.g[A1][0] = c.g[T4][0];
                                                        frame.save(c, 7, 0x4cb0);
                                                        frame.save(c, 8, 0x4cc0);
                                                        c.g[A0][0] = c.g[FP][0];
                                                        frame.save(c, 9, 0x4cd0);
                                                        c.g[A2][0] = c.g[S4][0];
                                                        frame.save(c, 10, 0x4ce0);
                                                        frame.save(c, 11, 0x4cf0);
                                                        frame.save(c, 12, 0x4d00);
                                                        frame.save(c, 14, 0x4d20);
                                                        frame.save(c, 15, 0x4d30);
                                                        c.g[RA][0] = sx(0x0030f5c0);
                                                        frame.save(c, 25, 0x4d40);
                                                        call_ptr(c, 0x003e6574, 0x0030f5c0)?;
                                                        frame.restore(c, 25, 0x4d40);
                                                        frame.restore(c, 15, 0x4d30);
                                                        frame.restore(c, 14, 0x4d20);
                                                        frame.restore(c, 12, 0x4d00);
                                                        frame.restore(c, 11, 0x4cf0);
                                                        frame.restore(c, 10, 0x4ce0);
                                                        frame.restore(c, 9, 0x4cd0);
                                                        frame.restore(c, 8, 0x4cc0);
                                                        frame.restore(c, 7, 0x4cb0);
                                                        break 'b_30f5e4;
                                                    }
                                                }
                                                c.cycles += 8;
                                                c.g[V0][0] = c.lw(frame.at(c, 0x4c90));
                                                c.g[FP][0] =
                                                    sx((c.g[FP][0] as u32).wrapping_add(0x110));
                                                c.g[S1][0] =
                                                    sx((c.g[S1][0] as u32).wrapping_add(0x110));
                                                c.g[A3][0] =
                                                    sx((c.g[A3][0] as u32).wrapping_add(0x110));
                                                c.g[V0][0] =
                                                    sx((c.g[V0][0] as u32).wrapping_add(0x1));
                                                c.g[T7][0] =
                                                    sx((c.g[T7][0] as u32).wrapping_add(0x110));
                                                c.sw(frame.at(c, 0x4c90), c.g[V0][0]);
                                                c.g[T6][0] =
                                                    sx((c.g[T6][0] as u32).wrapping_add(0x110));
                                                break 'b_30f604;
                                            }
                                        }
                                        'b_30f660: {
                                            'b_30f648: {
                                                c.cycles += 14;
                                                c.lwc1(0, (c.g[S0][0] as u32).wrapping_add(0x108));
                                                c.g[AT][0] = 0x3f800000;
                                                c.mtc1(1, 3);
                                                c.sd(c.g[S0][0] as u32, c.g[S2][0]);
                                                c.sub_s(0, 3, 0);
                                                c.lwc1(2, (c.g[S0][0] as u32).wrapping_add(0x10c));
                                                c.lwc1(1, (c.g[T3][0] as u32).wrapping_add(0xc));
                                                c.add_s(2, 2, 1);
                                                c.mul_s(0, 0, 1);
                                                c.div_s(1, 0, 2);
                                                c.c_lt_s(1, 20);
                                                let t = !c.fcc();
                                                c.swc1(2, (c.g[S0][0] as u32).wrapping_add(0x10c));
                                                if t {
                                                    break 'b_30f648;
                                                } else {
                                                    c.cycles += 3;
                                                    c.mtc1(0, 1);
                                                    let t = true;
                                                    c.g[V0][0] = sx((c.g[S4][0] as u32)
                                                        .wrapping_add(c.g[T2][0] as u32));
                                                    if t {
                                                        break 'b_30f660;
                                                    } else {
                                                        break 'b_30f648;
                                                    }
                                                }
                                            }
                                            'b_30f65c: {
                                                c.cycles += 5;
                                                c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x3238));
                                                c.c_le_s(0, 1);
                                                if c.fcc() {
                                                    c.mov_s(1, 3);
                                                    break 'b_30f65c;
                                                } else {
                                                    break 'b_30f65c;
                                                }
                                            }
                                            c.cycles += 1;
                                            c.g[V0][0] =
                                                sx((c.g[S4][0] as u32)
                                                    .wrapping_add(c.g[T2][0] as u32));
                                            break 'b_30f660;
                                        }
                                        c.cycles += 2;
                                        c.g[V0][0] =
                                            sx((c.g[S3][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                        c.swc1(1, c.g[V0][0] as u32);
                                        break 'b_30f668;
                                    }
                                    c.cycles += 5;
                                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x110));
                                    c.g[T4][0] = sx((c.g[T4][0] as u32).wrapping_add(0x110));
                                    c.g[S6][0] = sx((c.g[S6][0] as u32).wrapping_sub(0x1));
                                    let t = c.g[S6][0] != 0u64;
                                    c.g[T2][0] = sx((c.g[T2][0] as u32).wrapping_add(0x110));
                                    if t {
                                        if event_due(c) {
                                            deliver_event_here(c, 0x0030f530);
                                        }
                                        continue 'l_30f530;
                                    } else {
                                        break 'b_30f67c;
                                    }
                                }
                            }
                        }
                        c.cycles += 1;
                        c.g[V1][0] = c.lw(frame.at(c, 0x4c80));
                        break 'b_30f680;
                    }
                    c.cycles += 4;
                    c.g[S7][0] = c.g[T9][0];
                    c.g[V0][0] = ((c.g[S7][0] as i64) < (c.g[V1][0] as i64)) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V1][0] = c.lw(frame.at(c, 0x4c84));
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x0030f370);
                        }
                        continue 'l_30f370;
                    } else {
                        break 'b_30f690;
                    }
                }
            }
        }
        'b_30ffcc: {
            c.cycles += 3;
            c.g[A0][0] = c.lw(frame.at(c, 0x4c90));
            let t = (c.g[A0][0] as i64) <= 0;
            c.g[T9][0] = 0u64;
            if t {
                break 'b_30ffcc;
            } else {
                c.cycles += 1;
                c.g[A2][0] = sx((c.g[T9][0] as u32).wrapping_add(0x1));
                'l_30f6a0: loop {
                    'b_30ffb8: {
                        c.cycles += 4;
                        c.g[V0][0] = c.lw(frame.at(c, 0x4c80));
                        c.g[A1][0] = 0u64;
                        let t = (c.g[V0][0] as i64) <= 0;
                        c.sw(frame.at(c, 0x4ca0), c.g[A2][0]);
                        if t {
                            break 'b_30ffb8;
                        } else {
                            c.cycles += 4;
                            c.g[V0][0] = 0x110;
                            c.mult(0, 3, 25, 2);
                            c.sw(frame.at(c, 0x4c98), c.g[V1][0]);
                            c.g[A0][0] = c.lw(frame.at(c, 0x4c98));
                            'l_30f6c0: loop {
                                'b_30ffa8: {
                                    c.cycles += 11;
                                    c.g[V0][0] = sx((c.g[A1][0] as u32) << 2);
                                    c.g[A2][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1));
                                    c.mtc1(0, 0);
                                    c.g[V0][0] =
                                        sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                    c.sw(frame.at(c, 0x4ca4), c.g[A2][0]);
                                    c.g[V1][0] = sx(sp(c).wrapping_add(c.g[V0][0] as u32));
                                    c.lwc1(20, (c.g[V1][0] as u32).wrapping_add(0x848));
                                    c.c_eq_s(20, 0);
                                    if c.fcc() {
                                        c.g[A1][0] = c.lw(frame.at(c, 0x4ca4));
                                        break 'b_30ffa8;
                                    } else {
                                        'b_30ffa4: {
                                            c.cycles += 19;
                                            c.g[V1][0] = c.lw(frame.at(c, 0x4c84));
                                            c.g[V0][0] = 0x50;
                                            c.g[A0][0] = 0x14;
                                            c.g[S2][0] = 0u64;
                                            c.lo[0] = c.g[V1][0];
                                            c.madd(0, 19, 5, 2);
                                            c.g[V1][0] = c.lw(c.g[S3][0] as u32);
                                            c.g[V0][0] = c.g[V1][0] & 0xff;
                                            c.g[V1][0] = sx((c.g[V1][0] as u32) >> 8);
                                            c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                                            c.mult(0, 3, 3, 4);
                                            c.g[A0][0] = c.lw(frame.at(c, 0x4c8c));
                                            c.g[V0][0] =
                                                sx((c.g[A0][0] as u32)
                                                    .wrapping_add(c.g[V0][0] as u32));
                                            c.g[A0][0] = c.lw(c.g[V0][0] as u32);
                                            c.g[A1][0] =
                                                c.lw((c.g[A0][0] as u32).wrapping_add(0x8));
                                            c.g[V1][0] =
                                                sx((c.g[V1][0] as u32)
                                                    .wrapping_add(c.g[A1][0] as u32));
                                            c.g[V1][0] =
                                                c.lhu((c.g[V1][0] as u32).wrapping_add(0x8));
                                            let t = c.g[V1][0] == 0u64;
                                            c.sw(frame.at(c, 0x4c9c), c.g[V1][0]);
                                            if t {
                                                break 'b_30ffa4;
                                            } else {
                                                c.cycles += 2;
                                                c.g[A1][0] = c.lw(c.g[S3][0] as u32);
                                                'l_30f740: loop {
                                                    'b_30ff94: {
                                                        'b_30ff90: {
                                                            c.cycles += 22;
                                                            c.g[V1][0] = 0x14;
                                                            c.g[A2][0] = c.lw(frame.at(c, 0x4c8c));
                                                            c.g[V0][0] = c.g[A1][0] & 0xff;
                                                            c.g[A3][0] = c.lw((c.g[S5][0] as u32)
                                                                .wrapping_add(0x14));
                                                            c.g[A1][0] =
                                                                sx((c.g[A1][0] as u32) >> 8);
                                                            c.g[V0][0] =
                                                                sx((c.g[V0][0] as u32) << 2);
                                                            c.g[V0][0] = sx((c.g[A2][0] as u32)
                                                                .wrapping_add(c.g[V0][0] as u32));
                                                            c.mult(0, 5, 5, 3);
                                                            c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                                                            c.g[A0][0] = c.lw((c.g[V1][0] as u32)
                                                                .wrapping_add(0x8));
                                                            c.g[A2][0] = c.lw((c.g[V1][0] as u32)
                                                                .wrapping_add(0xc));
                                                            c.g[A0][0] = sx((c.g[A0][0] as u32)
                                                                .wrapping_add(c.g[A1][0] as u32));
                                                            c.g[V1][0] = c.lhu(
                                                                (c.g[A0][0] as u32)
                                                                    .wrapping_add(0xa),
                                                            );
                                                            c.g[V0][0] = c.lw((c.g[A0][0] as u32)
                                                                .wrapping_add(0x4));
                                                            c.mult(0, 3, 18, 3);
                                                            c.g[V0][0] = sx((c.g[V0][0] as u32)
                                                                .wrapping_add(c.g[V1][0] as u32));
                                                            c.g[V0][0] =
                                                                sx((c.g[V0][0] as u32) << 3);
                                                            c.g[V0][0] = sx((c.g[V0][0] as u32)
                                                                .wrapping_add(c.g[A2][0] as u32));
                                                            c.g[V0][0] = c.lbu(
                                                                (c.g[V0][0] as u32)
                                                                    .wrapping_add(0x4),
                                                            );
                                                            c.g[A3][0] = ((c.g[A3][0] as i64)
                                                                < (c.g[V0][0] as i64))
                                                                as u64;
                                                            let t = c.g[A3][0] != 0u64;
                                                            c.g[T5][0] = sx((c.g[S2][0] as u32)
                                                                .wrapping_add(0x1));
                                                            if t {
                                                                break 'b_30ff90;
                                                            } else {
                                                                c.cycles += 6;
                                                                c.g[V1][0] = c
                                                                    .lw((c.g[S5][0] as u32)
                                                                        .wrapping_add(0x1c));
                                                                c.g[V0][0] =
                                                                    sx((c.g[V0][0] as u32) << 2);
                                                                c.g[V0][0] = sx((c.g[V0][0]
                                                                    as u32)
                                                                    .wrapping_add(
                                                                        c.g[V1][0] as u32,
                                                                    ));
                                                                c.g[V0][0] =
                                                                    c.lw(c.g[V0][0] as u32);
                                                                let t = (c.g[V0][0] as i64) < 0;
                                                                c.g[A0][0] = 0x58;
                                                                if t {
                                                                    break 'b_30ff90;
                                                                } else {
                                                                    c.cycles += 12;
                                                                    c.g[A1][0] = c
                                                                        .lw((c.g[S5][0] as u32)
                                                                            .wrapping_add(0xc));
                                                                    c.mult(0, 4, 2, 4);
                                                                    c.g[A2][0] =
                                                                        c.lw(frame.at(c, 0x4c98));
                                                                    c.g[V0][0] =
                                                                        sx(frame.at(c, 0x840));
                                                                    c.g[V1][0] = sx((c.g[V0][0]
                                                                        as u32)
                                                                        .wrapping_add(
                                                                            c.g[A2][0] as u32,
                                                                        ));
                                                                    c.g[FP][0] = c.g[V0][0];
                                                                    c.g[V1][0] =
                                                                        c.ld(c.g[V1][0] as u32);
                                                                    c.g[S6][0] = sx((c.g[A1][0]
                                                                        as u32)
                                                                        .wrapping_add(
                                                                            c.g[A0][0] as u32,
                                                                        ));
                                                                    c.g[V0][0] = c
                                                                        .ld((c.g[S6][0] as u32)
                                                                            .wrapping_add(0x10));
                                                                    c.g[V0][0] =
                                                                        c.g[V0][0] & c.g[V1][0];
                                                                    if c.g[V0][0] == 0u64 {
                                                                        c.g[V1][0] =
                                                                            c.lw(
                                                                                frame.at(c, 0x4c9c)
                                                                            );
                                                                        break 'b_30ff94;
                                                                    } else {
                                                                        'b_30f984: {
                                                                            'b_30f980: {
                                                                                c.cycles += 3;
                                                                                c.g[S0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x4c));
                                                                                let t = c.g[S0][0]
                                                                                    == 0u64;
                                                                                c.g[S7][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0xc));
                                                                                if t {
                                                                                    break 'b_30f980;
                                                                                } else {
                                                                                    c.cycles += 8;
                                                                                    c.g[V0][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x10));
                                                                                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S7][0] as u32));
                                                                                    c.g[V0][0] = c
                                                                                        .g[V1][0]
                                                                                        >> (c.g
                                                                                            [V0]
                                                                                            [0]
                                                                                            & 63);
                                                                                    c.g[V0][0] = c
                                                                                        .g[V0][0]
                                                                                        & 0x1;
                                                                                    c.g[V0][0] = c
                                                                                        .g[V0][0]
                                                                                        << 32;
                                                                                    c.g[V0][0] = ((c
                                                                                        .g[V0][0]
                                                                                        as i64)
                                                                                        >> 32)
                                                                                        as u64;
                                                                                    if c.g[V0][0]
                                                                                        == 0u64
                                                                                    {
                                                                                        c.g[V0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x44));
                                                                                        break 'b_30f984;
                                                                                    } else {
                                                                                        'b_30f848: {
                                                                                            'b_30f838: {
                                                                                                c.cycles += 6;
                                                                                                c.g[AT][0] = 0x3f800000;
                                                                                                c.mtc1(1, 0);
                                                                                                c.c_eq_s(20, 0);
                                                                                                let t = !c.fcc();
                                                                                                c.g[V0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x8));
                                                                                                if t
                                                                                                {
                                                                                                    break 'b_30f838;
                                                                                                } else {
                                                                                                    c.cycles += 5;
                                                                                                    c.g[V1][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x3c));
                                                                                                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                                                                                                    c.g[S4][0] = c.g[V0][0];
                                                                                                    let t = true;
                                                                                                    c.g[S1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                                                                                    if t {
    break 'b_30f848;
    } else {
    break 'b_30f838;
    }
                                                                                                }
                                                                                            }
                                                                                            c.cycles += 4;
                                                                                            c.g[V1][0] = sx((c.g[V0][0] as u32) << 2);
                                                                                            c.g[V0][0] = sx(frame.at(c, 0x20));
                                                                                            c.g[S4][0] = c.g[V1][0];
                                                                                            c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                                                                                            break 'b_30f848;
                                                                                        }
                                                                                        'b_30f914: {
                                                                                            'b_30f8d8: {
                                                                                                c.cycles += 3;
                                                                                                c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x40));
                                                                                                let t = c.g[V0][0] == 0u64;
                                                                                                c.g[T5][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                                                                                                if t
                                                                                                {
                                                                                                    break 'b_30f8d8;
                                                                                                } else {
                                                                                                    c.cycles += 17;
                                                                                                    c.g[V0][0] = c.lbu(c.g[S3][0] as u32);
                                                                                                    c.g[V1][0] = c.lw(frame.at(c, 0x4c8c));
                                                                                                    c.g[A1][0] = sx(frame.at(c, 0x220));
                                                                                                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                                                                                                    c.g[A2][0] = c.g[S3][0];
                                                                                                    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                                                                                    c.g[A3][0] = c.g[S2][0];
                                                                                                    c.g[A0][0] = c.lw(c.g[V0][0] as u32);
                                                                                                    c.g[T0][0] = 0u64;
                                                                                                    frame.save(c, 13, 0x4d10);
                                                                                                    c.g[T1][0] = c.g[S0][0];
                                                                                                    c.g[RA][0] = sx(0x0030f888);
                                                                                                    frame.save(c, 25, 0x4d40);
                                                                                                    call_ptr(c, 0x00311318, 0x0030f888)?;
                                                                                                    c.g[A1][0] = 0u64;
                                                                                                    frame.restore(c, 13, 0x4d10);
                                                                                                    let t = (c.g[S0][0] as i64) <= 0;
                                                                                                    frame.restore(c, 25, 0x4d40);
                                                                                                    if t {
    break 'b_30f914;
    } else {
    c.cycles += 2;
    c.g[A3][0] = sx(frame.at(c, 0x220));
    c.g[A2][0] = c.g[S1][0];
    'l_30f8a0: loop {
    c.cycles += 12;
    c.g[V0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x40));
    c.g[V1][0] = sx((c.g[A1][0] as u32) << 2);
    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1));
    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
    c.g[A0][0] = ((c.g[A1][0] as i64) < (c.g[S0][0] as i64)) as u64;
    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
    c.g[V0][0] = sx((c.g[A3][0] as u32).wrapping_add(c.g[V0][0] as u32));
    c.lwc1(0, c.g[V0][0] as u32);
    c.swc1(0, c.g[A2][0] as u32);
    let t = c.g[A0][0] != 0u64;
    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x4));
    if t {
    if event_due(c) { deliver_event_here(c, 0x0030f8a0); } continue 'l_30f8a0;
    } else {
    c.cycles += 2;
    let t = true;

    if t {
    break 'b_30f914;
    } else {
    break 'b_30f8d8;
    }
    }
    }
    }
                                                                                                }
                                                                                            }
                                                                                            c.cycles += 15;
                                                                                            c.g[V0][0] = c.lbu(c.g[S3][0] as u32);
                                                                                            c.g[A0][0] = c.lw(frame.at(c, 0x4c8c));
                                                                                            c.g[A1][0] = c.g[S1][0];
                                                                                            c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                                                                                            c.g[A2][0] = c.g[S3][0];
                                                                                            c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                                                                            c.g[A3][0] = c.g[S2][0];
                                                                                            c.g[A0][0] = c.lw(c.g[V0][0] as u32);
                                                                                            c.g[T0][0] = 0u64;
                                                                                            frame.save(c, 13, 0x4d10);
                                                                                            c.g[T1][0] = c.g[S0][0];
                                                                                            c.g[RA][0] = sx(0x0030f90c);
                                                                                            frame.save(c, 25, 0x4d40);
                                                                                            call_ptr(c, 0x00311318, 0x0030f90c)?;
                                                                                            frame.restore(c, 25, 0x4d40);
                                                                                            frame.restore(c, 13, 0x4d10);
                                                                                            break 'b_30f914;
                                                                                        }
                                                                                        'b_30f940: {
                                                                                            c.cycles += 6;
                                                                                            c.g[AT][0] = 0x3f800000;
                                                                                            c.mtc1(
                                                                                                1,
                                                                                                1,
                                                                                            );
                                                                                            c.c_eq_s(20, 1);
                                                                                            let t = !c.fcc();
                                                                                            c.g[V1][0] = 0x1;
                                                                                            if t {
                                                                                                break 'b_30f940;
                                                                                            } else {
                                                                                                c.cycles += 5;
                                                                                                c.g[V0][0] = sx((c.g[S7][0] as u32) << 2);
                                                                                                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(sp(c)));
                                                                                                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x820));
                                                                                                let t = true;
                                                                                                c.sw(c.g[V0][0] as u32, c.g[V1][0]);
                                                                                                if t
                                                                                                {
                                                                                                    break 'b_30f980;
                                                                                                } else {
                                                                                                    break 'b_30f940;
                                                                                                }
                                                                                            }
                                                                                        }
                                                                                        c.cycles +=
                                                                                            4;
                                                                                        c.g[V0][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x3c));
                                                                                        c.sub_s(
                                                                                            2, 1,
                                                                                            20,
                                                                                        );
                                                                                        let t = (c.g
                                                                                            [S0][0]
                                                                                            as i64)
                                                                                            <= 0;
                                                                                        c.g[V0][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                                                                        if t {
                                                                                            break 'b_30f980;
                                                                                        } else {
                                                                                            c.cycles += 2;
                                                                                            c.g[A1][0] = c.g[S1][0];
                                                                                            c.g[T1][0] = c.g[S0][0];
                                                                                            'l_30f958: loop {
                                                                                                c.cycles += 10;
                                                                                                c.lwc1(1, c.g[V0][0] as u32);
                                                                                                c.g[T1][0] = sx((c.g[T1][0] as u32).wrapping_sub(0x1));
                                                                                                c.lwc1(0, c.g[A1][0] as u32);
                                                                                                c.mul_s(1, 2, 1);
                                                                                                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x4));
                                                                                                c.mul_s(0, 20, 0);
                                                                                                c.add_s(1, 1, 0);
                                                                                                c.swc1(1, c.g[V0][0] as u32);
                                                                                                let t = c.g[T1][0] != 0u64;
                                                                                                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x4));
                                                                                                if t
                                                                                                {
                                                                                                    if event_due(c) { deliver_event_here(c, 0x0030f958); }
                                                                                                    continue 'l_30f958;
                                                                                                } else {
                                                                                                    break 'b_30f980;
                                                                                                }
                                                                                            }
                                                                                        }
                                                                                    }
                                                                                }
                                                                            }
                                                                            c.cycles += 1;
                                                                            c.g[V0][0] = c.lw((c.g
                                                                                [S6][0]
                                                                                as u32)
                                                                                .wrapping_add(
                                                                                    0x44,
                                                                                ));
                                                                            break 'b_30f984;
                                                                        }
                                                                        'b_30f9c4: {
                                                                            c.cycles += 2;
                                                                            let t = (c.g[V0][0]
                                                                                as i64)
                                                                                <= 0;
                                                                            c.g[A3][0] = c.g[S2][0];
                                                                            if t {
                                                                                break 'b_30f9c4;
                                                                            } else {
                                                                                c.cycles += 14;
                                                                                c.g[V0][0] = c.lbu(
                                                                                    c.g[S3][0]
                                                                                        as u32,
                                                                                );
                                                                                c.g[V1][0] =
                                                                                    c.lw(frame.at(
                                                                                        c, 0x4c8c,
                                                                                    ));
                                                                                c.g[A1][0] =
                                                                                    sx(frame.at(
                                                                                        c, 0x420,
                                                                                    ));
                                                                                c.g[V0][0] =
                                                                                    sx((c.g[V0][0]
                                                                                        as u32)
                                                                                        << 2);
                                                                                c.g[A2][0] =
                                                                                    c.g[S3][0];
                                                                                c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                                                                c.g[T0][0] = 0u64;
                                                                                c.g[A0][0] = c
                                                                                    .lw(c.g[V0][0]
                                                                                        as u32);
                                                                                c.g[T1][0] = 0x80;
                                                                                frame.save(
                                                                                    c, 13, 0x4d10,
                                                                                );
                                                                                c.g[RA][0] =
                                                                                    sx(0x0030f9bc);
                                                                                frame.save(
                                                                                    c, 25, 0x4d40,
                                                                                );
                                                                                call_ptr(
                                                                                    c, 0x00311318,
                                                                                    0x0030f9bc,
                                                                                )?;
                                                                                frame.restore(
                                                                                    c, 25, 0x4d40,
                                                                                );
                                                                                frame.restore(
                                                                                    c, 13, 0x4d10,
                                                                                );
                                                                                break 'b_30f9c4;
                                                                            }
                                                                        }
                                                                        c.cycles += 7;
                                                                        c.g[T2][0] = c
                                                                            .lw((c.g[S6][0]
                                                                                as u32)
                                                                                .wrapping_add(0x4));
                                                                        c.g[V0][0] = c.lw((c.g[S6]
                                                                            [0]
                                                                            as u32)
                                                                            .wrapping_add(0x44));
                                                                        c.g[T0][0] = c.g[T2][0];
                                                                        c.g[V0][0] =
                                                                            sx((c.g[T0][0] as u32)
                                                                                .wrapping_add(
                                                                                    c.g[V0][0]
                                                                                        as u32,
                                                                                ));
                                                                        c.g[V0][0] = ((c.g[T0][0]
                                                                            as i64)
                                                                            < (c.g[V0][0] as i64))
                                                                            as u64;
                                                                        let t = c.g[V0][0] == 0u64;
                                                                        c.g[A3][0] = c.lw((c.g[S6]
                                                                            [0]
                                                                            as u32)
                                                                            .wrapping_add(0x38));
                                                                        if t {
                                                                            break 'b_30ff90;
                                                                        } else {
                                                                            c.cycles += 14;
                                                                            c.g[V0][0] = 0x110;
                                                                            c.g[V1][0] =
                                                                                sx((c.g[T0][0]
                                                                                    as u32)
                                                                                    << 2);
                                                                            c.mult(0, 4, 25, 2);
                                                                            c.g[A2][0] =
                                                                                sx((c.g[V1][0]
                                                                                    as u32)
                                                                                    .wrapping_add(
                                                                                        sp(c),
                                                                                    ));
                                                                            c.g[V1][0] = c.g[A2][0];
                                                                            c.g[AT][0] = 0x3f800000;
                                                                            c.mtc1(1, 6);
                                                                            c.g[T4][0] =
                                                                                sx((c.g[A2][0]
                                                                                    as u32)
                                                                                    .wrapping_add(
                                                                                        0x720,
                                                                                    ));
                                                                            c.g[T1][0] =
                                                                                sx(frame
                                                                                    .at(c, 0x420));
                                                                            c.g[S0][0] =
                                                                                0xffffffffffffffff;
                                                                            c.g[S1][0] = 0x500000;
                                                                            c.g[T6][0] =
                                                                                sx((c.g[A0][0]
                                                                                    as u32)
                                                                                    .wrapping_add(
                                                                                        c.g[FP][0]
                                                                                            as u32,
                                                                                    ));
                                                                            c.g[T7][0] = 0x1;
                                                                            c.g[T3][0] =
                                                                                sx((c.g[V1][0]
                                                                                    as u32)
                                                                                    .wrapping_add(
                                                                                        0x620,
                                                                                    ));
                                                                            'l_30fa18: loop {
                                                                                'b_30ff74: {
                                                                                    c.cycles += 5;
                                                                                    c.g[V0][0] = c
                                                                                        .ld(
                                                                                        c.g[T6][0]
                                                                                            as u32,
                                                                                    );
                                                                                    c.g[V0][0] = c
                                                                                        .g[V0][0]
                                                                                        >> (c.g
                                                                                            [T0]
                                                                                            [0]
                                                                                            & 63);
                                                                                    c.g[V0][0] = c
                                                                                        .g[V0][0]
                                                                                        & 0x1;
                                                                                    if c.g[V0][0]
                                                                                        == 0u64
                                                                                    {
                                                                                        c.g[V0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x44));
                                                                                        break 'b_30ff74;
                                                                                    } else {
                                                                                        'b_30fa5c: {
                                                                                            'b_30fa50: {
                                                                                                c.cycles += 3;
                                                                                                c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x40));
                                                                                                let t = c.g[V0][0] == 0u64;
                                                                                                c.g[V1][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x20));
                                                                                                if t
                                                                                                {
                                                                                                    break 'b_30fa50;
                                                                                                } else {
                                                                                                    c.cycles += 6;
                                                                                                    c.g[V0][0] = c.lh((c.g[A3][0] as u32).wrapping_add(0x16));
                                                                                                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[T2][0] as u32));
                                                                                                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                                                                                                    c.g[A0][0] = c.g[V1][0];
                                                                                                    let t = true;
                                                                                                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                                                                                                    if t {
    break 'b_30fa5c;
    } else {
    break 'b_30fa50;
    }
                                                                                                }
                                                                                            }
                                                                                            c.cycles += 3;
                                                                                            c.g[V0][0] = sx((c.g[T0][0] as u32) << 2);
                                                                                            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                                                                                            c.g[A0][0] = c.g[V1][0];
                                                                                            break 'b_30fa5c;
                                                                                        }
                                                                                        'b_30fc28: {
                                                                                            c.cycles += 8;
                                                                                            c.g[A1][0] = c.lw(c.g[V0][0] as u32);
                                                                                            c.g[V0][0] = sx((c.g[T2][0] as u32) << 2);
                                                                                            c.g[V1][0] = c.lhu((c.g[A3][0] as u32).wrapping_add(0x14));
                                                                                            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                                                                            c.g[A0][0] = c.lw(c.g[V0][0] as u32);
                                                                                            c.g[V1][0] = c.g[V1][0] & 0x1;
                                                                                            let t = c.g[V1][0] == 0u64;
                                                                                            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(c.g[A0][0] as u32));
                                                                                            if t {
                                                                                                break 'b_30fc28;
                                                                                            } else {
                                                                                                'b_30fa9c: {
                                                                                                    'b_30fa98: {
                                                                                                        c.cycles += 4;
                                                                                                        c.c_eq_s(20, 6);
                                                                                                        let t = !c.fcc();
                                                                                                        c.g[V0][0] = sx((c.g[T0][0] as u32) << 4);
                                                                                                        if t {
    break 'b_30fa98;
    } else {
    c.cycles += 3;
    c.g[V1][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x24));
    let t = true;
    c.g[A0][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
    if t {
    break 'b_30fa9c;
    } else {
    break 'b_30fa98;
    }
    }
                                                                                                    }
                                                                                                    c.cycles += 1;
                                                                                                    c.g[A0][0] = c.g[SP][0];
                                                                                                    break 'b_30fa9c;
                                                                                                }
                                                                                                'b_30fb18: {
                                                                                                    c.cycles += 18;
                                                                                                    c.g[V0][0] = sx((c.g[A1][0] as u32) << 2);
                                                                                                    c.g[V1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1));
                                                                                                    c.g[V0][0] = sx((c.g[T1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                                                                                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                                                                                                    c.lwc1(5, c.g[V0][0] as u32);
                                                                                                    c.g[V1][0] = sx((c.g[T1][0] as u32).wrapping_add(c.g[V1][0] as u32));
                                                                                                    c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2));
                                                                                                    c.swc1(5, c.g[A0][0] as u32);
                                                                                                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                                                                                                    c.g[V0][0] = sx((c.g[T1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                                                                                    c.lwc1(3, c.g[V1][0] as u32);
                                                                                                    c.swc1(3, (c.g[A0][0] as u32).wrapping_add(0x4));
                                                                                                    c.lwc1(4, c.g[V0][0] as u32);
                                                                                                    c.swc1(6, (c.g[A0][0] as u32).wrapping_add(0xc));
                                                                                                    c.swc1(4, (c.g[A0][0] as u32).wrapping_add(0x8));
                                                                                                    c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x40));
                                                                                                    let t = c.g[V0][0] == 0u64;
                                                                                                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3));
                                                                                                    if t {
    break 'b_30fb18;
    } else {
    c.cycles += 13;
    c.lwc1(0, (c.g[A3][0] as u32).wrapping_add(0x40));
    c.lwc1(1, (c.g[A3][0] as u32).wrapping_add(0x44));
    c.lwc1(2, (c.g[A3][0] as u32).wrapping_add(0x48));
    c.mul_s(0, 5, 0);
    c.mul_s(1, 3, 1);
    c.mul_s(2, 4, 2);
    c.lwc1(3, (c.g[A3][0] as u32).wrapping_add(0x4c));
    frame.save_fpr(c, 0, 0x4c40);
    frame.save_fpr(c, 1, 0x4c44);
    frame.save_fpr(c, 2, 0x4c48);
    frame.save_fpr(c, 3, 0x4c4c);
    frame.restore(c, 2, 0x4c40);
    c.sq(2, c.g[A0][0] as u32);
    break 'b_30fb18;
    }
                                                                                                }
                                                                                                'b_30fbe8: {
                                                                                                    c.cycles += 3;
                                                                                                    c.g[V0][0] = c.lh((c.g[A3][0] as u32).wrapping_add(0x10));
                                                                                                    let t = c.g[V0][0] != c.g[S0][0];

                                                                                                    if t {
    break 'b_30fbe8;
    } else {
    'b_30fbdc: {
    'b_30fb74: {
    c.cycles += 5;
    c.lwc1(1, (c.g[A0][0] as u32).wrapping_add(0xc));
    c.mtc1(0, 0);
    c.c_eq_s(1, 0);
    let t = !c.fcc();

    if t {
    break 'b_30fb74;
    } else {
    c.cycles += 15;
    c.lqc2(4, (c.g[S3][0] as u32).wrapping_add(0x30));
    c.lqc2(5, c.g[A0][0] as u32);
    c.vu0().sub(0b0001, 8, 8, Src::Vec(8));
    c.vu0().opmula(4, 5);
    c.vu0().opmsub(6, 5, 4);
    c.vu0().opmula(4, 6);
    c.vu0().opmsub(7, 6, 4);
    c.vu0().mula(0b1110, 5, Src::Bc(0, W));
    c.vu0().madda(0b1110, 6, Src::Bc(4, W));
    c.vu0().madda(0b1110, 6, Src::Bc(4, W));
    c.vu0().madda(0b1110, 7, Src::Bc(0, W));
    c.vu0().madd(0b1110, 8, 7, Src::Bc(0, W));
    c.sqc2(8, frame.at(c, 0x4c50));
    let t = true;
    frame.restore(c, 2, 0x4c50);
    if t {
    break 'b_30fbdc;
    } else {
    break 'b_30fb74;
    }
    }
    }
    c.cycles += 26;
    c.lqc2(3, c.g[A0][0] as u32);
    c.lqc2(4, (c.g[S1][0] as u32).wrapping_sub(0xed0));
    c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
    c.sqc2(5, frame.at(c, 0x4c70));
    frame.restore(c, 2, 0x4c70);
    frame.save(c, 2, 0x4c60);
    c.lqc2(4, (c.g[S3][0] as u32).wrapping_add(0x30));
    c.lqc2(5, frame.at(c, 0x4c60));
    c.vu0().sub(0b0001, 8, 8, Src::Vec(8));
    c.vu0().opmula(4, 5);
    c.vu0().opmsub(6, 5, 4);
    c.vu0().opmula(4, 6);
    c.vu0().opmsub(7, 6, 4);
    c.vu0().mula(0b1110, 5, Src::Bc(0, W));
    c.vu0().madda(0b1110, 6, Src::Bc(4, W));
    c.vu0().madda(0b1110, 6, Src::Bc(4, W));
    c.vu0().madda(0b1110, 7, Src::Bc(0, W));
    c.vu0().madd(0b1110, 8, 7, Src::Bc(0, W));
    c.sqc2(8, frame.at(c, 0x4c70));
    frame.restore(c, 2, 0x4c70);
    frame.save(c, 2, 0x4c50);
    c.lqc2(3, frame.at(c, 0x4c50));
    c.lqc2(4, (c.g[S3][0] as u32).wrapping_add(0x20));
    c.vu0().add(0b1111, 5, 3, Src::Vec(4));
    c.sqc2(5, frame.at(c, 0x4c70));
    frame.restore(c, 2, 0x4c70);
    break 'b_30fbdc;
    }
    c.cycles += 3;
    frame.save(c, 2, 0x4c40);
    frame.restore(c, 2, 0x4c40);
    c.sq(2, c.g[A0][0] as u32);
    break 'b_30fbe8;
    }
                                                                                                }
                                                                                                'b_30fc00: {
                                                                                                    c.cycles += 4;
                                                                                                    c.c_eq_s(20, 6);
                                                                                                    if !c.fcc() {
    c.g[V0][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x24));
    break 'b_30fc00;
    } else {
    c.cycles += 2;
    let t = true;
    c.sw(c.g[T4][0] as u32, c.g[T7][0]);
    if t {
    break 'b_30fc28;
    } else {
    break 'b_30fc00;
    }
    }
                                                                                                }
                                                                                                c.cycles += 10;
                                                                                                c.g[V1][0] = sx((c.g[T0][0] as u32) << 4);
                                                                                                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                                                                                c.mfc1(2, 20);
                                                                                                c.lqc2(4, c.g[V1][0] as u32);
                                                                                                c.qmtc2(2, 3);
                                                                                                c.lqc2(5, c.g[A0][0] as u32);
                                                                                                c.vu0().mula(0b1111, 4, Src::Bc(0, W));
                                                                                                c.vu0().msuba(0b1111, 4, Src::Bc(3, X));
                                                                                                c.vu0().madd(0b1111, 4, 5, Src::Bc(3, X));
                                                                                                c.sqc2(4, c.g[V1][0] as u32);
                                                                                                break 'b_30fc28;
                                                                                            }
                                                                                        }
                                                                                        c.cycles +=
                                                                                            4;
                                                                                        c.g[V0][0] = c.lhu((c.g[A3][0] as u32).wrapping_add(0x14));
                                                                                        c.g[V0]
                                                                                            [0] = c
                                                                                            .g[V0]
                                                                                            [0]
                                                                                            & 0x2;
                                                                                        if c.g[V0]
                                                                                            [0]
                                                                                            == 0u64
                                                                                        {
                                                                                            c.g[V0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x44));
                                                                                            break 'b_30ff74;
                                                                                        } else {
                                                                                            'b_30fc58: {
                                                                                                'b_30fc54: {
                                                                                                    c.cycles += 4;
                                                                                                    c.c_eq_s(20, 6);
                                                                                                    let t = !c.fcc();
                                                                                                    c.g[V0][0] = sx((c.g[T0][0] as u32) << 4);
                                                                                                    if t {
    break 'b_30fc54;
    } else {
    c.cycles += 3;
    c.g[V1][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x28));
    let t = true;
    c.g[A2][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
    if t {
    break 'b_30fc58;
    } else {
    break 'b_30fc54;
    }
    }
                                                                                                }
                                                                                                c.cycles += 1;
                                                                                                c.g[A2][0] = sx(frame.at(c, 0x10));
                                                                                                break 'b_30fc58;
                                                                                            }
                                                                                            'b_30fe98: {
                                                                                                c.cycles += 85;
                                                                                                c.g[V0][0] = sx((c.g[A1][0] as u32) << 2);
                                                                                                c.g[V0][0] = sx((c.g[T1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                                                                                c.lwc1(2, (c.g[V0][0] as u32).wrapping_add(0x8));
                                                                                                c.lwc1(1, (c.g[V0][0] as u32).wrapping_add(0x4));
                                                                                                c.lwc1(0, c.g[V0][0] as u32);
                                                                                                frame.save_fpr(c, 1, 0x4c44);
                                                                                                frame.save_fpr(c, 2, 0x4c48);
                                                                                                frame.save_fpr(c, 0, 0x4c40);
                                                                                                c.sw(frame.at(c, 0x4c4c), 0u64);
                                                                                                c.lqc2(3, frame.at(c, 0x4c40));
                                                                                                c.vu0().add(0b1110, 4, 0, Src::Bc(0, W));
                                                                                                c.vu0().abs(0b1110, 6, 3);
                                                                                                c.vu0().ftoi(0, 0b1111, 8, 3);
                                                                                                c.vu0().add(0b1110, 7, 3, Src::Vec(6));
                                                                                                c.qmfc2(4, 8);
                                                                                                c.vu0().ftoi(0, 0b1110, 6, 4);
                                                                                                c.qmfc2(5, 7);
                                                                                                c.pceqw(5, 5, 0);
                                                                                                c.paddw(4, 4, 5);
                                                                                                c.psraw(5, 4, 1);
                                                                                                c.qmtc2(5, 7);
                                                                                                c.qmfc2(2, 6);
                                                                                                c.paddw(2, 2, 4);
                                                                                                c.vu0().itof(0, 0b1111, 7, 7);
                                                                                                c.psllw(4, 4, 15);
                                                                                                c.psllw(4, 4, 15);
                                                                                                c.pceqw(5, 4, 0);
                                                                                                c.vu0().suba(0b1110, 3, Src::Vec(7));
                                                                                                c.vu0().msub(0b1110, 3, 7, Src::Bc(0, W));
                                                                                                c.pcgtw(4, 4, 0);
                                                                                                c.por(4, 4, 5);
                                                                                                c.vu0().suba(0b1110, 3, Src::Bc(0, W));
                                                                                                c.vu0().msub(0b1110, 5, 4, Src::Bc(0, W));
                                                                                                c.psllw(2, 2, 15);
                                                                                                c.psllw(2, 2, 15);
                                                                                                c.vu0().mul(0b1110, 5, 5, Src::Vec(3));
                                                                                                c.vu0().sub(0b1110, 9, 0, Src::Vec(5));
                                                                                                c.vu0().mula(0b1110, 9, Src::Vec(5));
                                                                                                c.vu0().madd(0b1110, 10, 4, Src::Bc(0, W));
                                                                                                c.qmfc2(5, 9);
                                                                                                c.pand(5, 5, 4);
                                                                                                c.qmfc2(3, 5);
                                                                                                c.pnor(4, 4, 0);
                                                                                                c.pand(4, 4, 3);
                                                                                                c.por(5, 5, 4);
                                                                                                frame.save(c, 5, 0x4c50);
                                                                                                c.sqc2(10, frame.at(c, 0x4c60));
                                                                                                frame.restore_fpr(c, 0, 0x4c60);
                                                                                                c.sqrt_s(0, 0);
                                                                                                frame.save_fpr(c, 0, 0x4c60);
                                                                                                frame.restore_fpr(c, 0, 0x4c64);
                                                                                                c.sqrt_s(0, 0);
                                                                                                frame.save_fpr(c, 0, 0x4c64);
                                                                                                frame.restore_fpr(c, 0, 0x4c68);
                                                                                                c.sqrt_s(0, 0);
                                                                                                frame.save_fpr(c, 0, 0x4c68);
                                                                                                c.lqc2(3, frame.at(c, 0x4c60));
                                                                                                c.pceqw(5, 2, 0);
                                                                                                c.pcgtw(2, 2, 0);
                                                                                                c.por(2, 2, 5);
                                                                                                c.vu0().sub(0b1110, 4, 0, Src::Vec(3));
                                                                                                c.qmfc2(5, 3);
                                                                                                c.pand(5, 5, 2);
                                                                                                c.pnor(2, 2, 0);
                                                                                                c.qmfc2(3, 4);
                                                                                                c.pand(2, 2, 3);
                                                                                                c.por(5, 5, 2);
                                                                                                frame.save(c, 5, 0x4c60);
                                                                                                frame.restore_fpr(c, 4, 0x4c50);
                                                                                                frame.restore_fpr(c, 0, 0x4c54);
                                                                                                frame.restore_fpr(c, 1, 0x4c68);
                                                                                                c.mul_s(0, 4, 0);
                                                                                                frame.restore_fpr(c, 5, 0x4c58);
                                                                                                frame.restore_fpr(c, 2, 0x4c64);
                                                                                                frame.restore_fpr(c, 3, 0x4c60);
                                                                                                c.mul_s(1, 0, 1);
                                                                                                c.mul_s(4, 4, 2);
                                                                                                c.swc1(3, c.g[A2][0] as u32);
                                                                                                c.mul_s(0, 0, 5);
                                                                                                c.swc1(1, (c.g[A2][0] as u32).wrapping_add(0x4));
                                                                                                c.swc1(4, (c.g[A2][0] as u32).wrapping_add(0x8));
                                                                                                c.swc1(0, (c.g[A2][0] as u32).wrapping_add(0xc));
                                                                                                c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x40));
                                                                                                if c.g[V0][0] == 0u64 {
    c.g[V0][0] = c.lh((c.g[A3][0] as u32).wrapping_add(0x10));
    break 'b_30fe98;
    } else {
    'b_30fde0: {
    'b_30fdcc: {
    c.cycles += 4;
    c.g[V0][0] = c.lbu((c.g[A3][0] as u32).wrapping_add(0x1b));
    c.g[V0][0] = (c.g[V0][0] < 0x4u64) as u64;
    let t = c.g[V0][0] == 0u64;
    c.g[V0][0] = c.lbu((c.g[A3][0] as u32).wrapping_add(0x1b));
    if t {
    break 'b_30fdcc;
    } else {
    c.cycles += 4;
    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
    c.g[V0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[V0][0] as u32));
    let t = true;
    c.lwc1(3, c.g[V0][0] as u32);
    if t {
    break 'b_30fde0;
    } else {
    break 'b_30fdcc;
    }
    }
    }
    c.cycles += 5;
    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x4));
    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
    c.g[V0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[V0][0] as u32));
    c.lwc1(0, c.g[V0][0] as u32);
    c.neg_s(3, 0);
    break 'b_30fde0;
    }
    'b_30fe14: {
    'b_30fe00: {
    c.cycles += 4;
    c.g[V0][0] = c.lbu((c.g[A3][0] as u32).wrapping_add(0x18));
    c.g[V0][0] = (c.g[V0][0] < 0x4u64) as u64;
    let t = c.g[V0][0] == 0u64;
    c.g[V0][0] = c.lbu((c.g[A3][0] as u32).wrapping_add(0x18));
    if t {
    break 'b_30fe00;
    } else {
    c.cycles += 4;
    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
    c.g[V0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[V0][0] as u32));
    let t = true;
    c.lwc1(2, c.g[V0][0] as u32);
    if t {
    break 'b_30fe14;
    } else {
    break 'b_30fe00;
    }
    }
    }
    c.cycles += 5;
    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x4));
    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
    c.g[V0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[V0][0] as u32));
    c.lwc1(0, c.g[V0][0] as u32);
    c.neg_s(2, 0);
    break 'b_30fe14;
    }
    'b_30fe48: {
    'b_30fe34: {
    c.cycles += 4;
    c.g[V0][0] = c.lbu((c.g[A3][0] as u32).wrapping_add(0x19));
    c.g[V0][0] = (c.g[V0][0] < 0x4u64) as u64;
    let t = c.g[V0][0] == 0u64;
    c.g[V0][0] = c.lbu((c.g[A3][0] as u32).wrapping_add(0x19));
    if t {
    break 'b_30fe34;
    } else {
    c.cycles += 4;
    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
    c.g[V0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[V0][0] as u32));
    let t = true;
    c.lwc1(1, c.g[V0][0] as u32);
    if t {
    break 'b_30fe48;
    } else {
    break 'b_30fe34;
    }
    }
    }
    c.cycles += 5;
    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x4));
    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
    c.g[V0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[V0][0] as u32));
    c.lwc1(0, c.g[V0][0] as u32);
    c.neg_s(1, 0);
    break 'b_30fe48;
    }
    'b_30fe7c: {
    'b_30fe68: {
    c.cycles += 4;
    c.g[V0][0] = c.lbu((c.g[A3][0] as u32).wrapping_add(0x1a));
    c.g[V0][0] = (c.g[V0][0] < 0x4u64) as u64;
    let t = c.g[V0][0] == 0u64;
    c.g[V0][0] = c.lbu((c.g[A3][0] as u32).wrapping_add(0x1a));
    if t {
    break 'b_30fe68;
    } else {
    c.cycles += 4;
    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
    c.g[V0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[V0][0] as u32));
    let t = true;
    c.lwc1(0, c.g[V0][0] as u32);
    if t {
    break 'b_30fe7c;
    } else {
    break 'b_30fe68;
    }
    }
    }
    c.cycles += 5;
    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x4));
    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
    c.g[V0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[V0][0] as u32));
    c.lwc1(0, c.g[V0][0] as u32);
    c.neg_s(0, 0);
    break 'b_30fe7c;
    }
    c.cycles += 7;
    frame.save_fpr(c, 3, 0x4c4c);
    frame.save_fpr(c, 2, 0x4c40);
    frame.save_fpr(c, 1, 0x4c44);
    frame.save_fpr(c, 0, 0x4c48);
    frame.restore(c, 2, 0x4c40);
    c.sq(2, c.g[A2][0] as u32);
    c.g[V0][0] = c.lh((c.g[A3][0] as u32).wrapping_add(0x10));
    break 'b_30fe98;
    }
                                                                                            }
                                                                                            'b_30fedc: {
                                                                                                c.cycles += 2;
                                                                                                let t = c.g[V0][0] != c.g[S0][0];

                                                                                                if t
                                                                                                {
                                                                                                    break 'b_30fedc;
                                                                                                } else {
                                                                                                    c.cycles += 15;
                                                                                                    c.lqc2(4, (c.g[S3][0] as u32).wrapping_add(0x30));
                                                                                                    c.lqc2(5, c.g[A2][0] as u32);
                                                                                                    c.vu0().mul(0b1111, 7, 4, Src::Vec(5));
                                                                                                    c.vu0().opmula(4, 5);
                                                                                                    c.vu0().opmsub(6, 5, 4);
                                                                                                    c.vu0().mula(0b1110, 4, Src::Bc(5, W));
                                                                                                    c.vu0().madda(0b1110, 5, Src::Bc(4, W));
                                                                                                    c.vu0().suba(0b0001, 7, Src::Bc(7, X));
                                                                                                    c.vu0().msuba(0b0001, 0, Src::Bc(7, Y));
                                                                                                    c.vu0().msub(0b0001, 8, 0, Src::Bc(7, Z));
                                                                                                    c.vu0().madd(0b1110, 8, 6, Src::Bc(0, W));
                                                                                                    c.sqc2(8, frame.at(c, 0x4c50));
                                                                                                    frame.restore(c, 2, 0x4c50);
                                                                                                    frame.save(c, 2, 0x4c40);
                                                                                                    c.sq(2, c.g[A2][0] as u32);
                                                                                                    break 'b_30fedc;
                                                                                                }
                                                                                            }
                                                                                            'b_30ff70: {
                                                                                                'b_30fef4: {
                                                                                                    c.cycles += 4;
                                                                                                    c.c_eq_s(20, 6);
                                                                                                    if !c.fcc() {
    c.g[A1][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x28));
    break 'b_30fef4;
    } else {
    c.cycles += 2;
    let t = true;
    c.sw(c.g[T3][0] as u32, c.g[T7][0]);
    if t {
    break 'b_30ff70;
    } else {
    break 'b_30fef4;
    }
    }
                                                                                                }
                                                                                                c.cycles += 31;
                                                                                                c.g[V0][0] = sx((c.g[T0][0] as u32) << 4);
                                                                                                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A1][0] as u32));
                                                                                                c.mfc1(4, 20);
                                                                                                c.lqc2(4, c.g[V0][0] as u32);
                                                                                                c.qmtc2(4, 3);
                                                                                                c.lqc2(5, c.g[A2][0] as u32);
                                                                                                c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
                                                                                                c.vu0().mul(0b1111, 7, 4, Src::Vec(5));
                                                                                                c.vu0().adda(0b1000, 7, Src::Bc(7, Y));
                                                                                                c.vu0().madda(0b1000, 6, Src::Bc(7, Z));
                                                                                                c.vu0().madd(0b1000, 7, 6, Src::Bc(7, W));
                                                                                                c.qmfc2(4, 7);
                                                                                                c.g[V1][0] = 0xffffffff80000000;
                                                                                                c.g[V1][0] = c.g[V1][0] & c.g[A0][0];
                                                                                                c.pextlw(3, 3, 3);
                                                                                                c.pextlw(3, 3, 3);
                                                                                                c.qmfc2(4, 5);
                                                                                                c.pxor(4, 4, 3);
                                                                                                c.qmtc2(4, 5);
                                                                                                c.vu0().mula(0b1111, 4, Src::Bc(0, W));
                                                                                                c.vu0().msuba(0b1111, 4, Src::Bc(3, X));
                                                                                                c.vu0().madd(0b1111, 3, 5, Src::Bc(3, X));
                                                                                                c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
                                                                                                c.vu0().mul(0b1111, 4, 3, Src::Vec(3));
                                                                                                c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
                                                                                                c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
                                                                                                c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
                                                                                                c.vu0().rsqrt(0, 3, 4, 0);
                                                                                                c.vu0().waitq();
                                                                                                c.vu0().mul(0b1111, 5, 3, Src::Q);
                                                                                                c.sqc2(5, c.g[V0][0] as u32);
                                                                                                break 'b_30ff70;
                                                                                            }
                                                                                            c.cycles += 1;
                                                                                            c.g[V0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x44));
                                                                                            break 'b_30ff74;
                                                                                        }
                                                                                    }
                                                                                }
                                                                                c.cycles += 7;
                                                                                c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_add(0x1));
                                                                                c.g[T3][0] = sx((c.g[T3][0] as u32).wrapping_add(0x4));
                                                                                c.g[T4][0] = sx((c.g[T4][0] as u32).wrapping_add(0x4));
                                                                                c.g[V0][0] = sx((c.g[T2][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                                                                c.g[V0][0] = ((c.g
                                                                                    [T0][0]
                                                                                    as i64)
                                                                                    < (c.g[V0][0]
                                                                                        as i64))
                                                                                    as u64;
                                                                                let t = c.g[V0][0]
                                                                                    != 0u64;
                                                                                c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x50));
                                                                                if t {
                                                                                    if event_due(c)
                                                                                    {
                                                                                        deliver_event_here(c, 0x0030fa18);
                                                                                    }
                                                                                    continue 'l_30fa18;
                                                                                } else {
                                                                                    break 'b_30ff90;
                                                                                }
                                                                            }
                                                                        }
                                                                    }
                                                                }
                                                            }
                                                        }
                                                        c.cycles += 1;
                                                        c.g[V1][0] = c.lw(frame.at(c, 0x4c9c));
                                                        break 'b_30ff94;
                                                    }
                                                    c.cycles += 4;
                                                    c.g[S2][0] = c.g[T5][0];
                                                    c.g[V0][0] = ((c.g[S2][0] as i64)
                                                        < (c.g[V1][0] as i64))
                                                        as u64;
                                                    if c.g[V0][0] != 0u64 {
                                                        c.g[A1][0] = c.lw(c.g[S3][0] as u32);
                                                        if event_due(c) {
                                                            deliver_event_here(c, 0x0030f740);
                                                        }
                                                        continue 'l_30f740;
                                                    } else {
                                                        break 'b_30ffa4;
                                                    }
                                                }
                                            }
                                        }
                                        c.cycles += 1;
                                        c.g[A1][0] = c.lw(frame.at(c, 0x4ca4));
                                        break 'b_30ffa8;
                                    }
                                }
                                c.cycles += 4;
                                c.g[A0][0] = c.lw(frame.at(c, 0x4c80));
                                c.g[V0][0] = ((c.g[A1][0] as i64) < (c.g[A0][0] as i64)) as u64;
                                let t = c.g[V0][0] != 0u64;
                                c.g[A0][0] = c.lw(frame.at(c, 0x4c98));
                                if t {
                                    if event_due(c) {
                                        deliver_event_here(c, 0x0030f6c0);
                                    }
                                    continue 'l_30f6c0;
                                } else {
                                    break 'b_30ffb8;
                                }
                            }
                        }
                    }
                    c.cycles += 5;
                    c.g[T9][0] = c.lw(frame.at(c, 0x4ca0));
                    c.g[A2][0] = c.lw(frame.at(c, 0x4c90));
                    c.g[V0][0] = ((c.g[T9][0] as i64) < (c.g[A2][0] as i64)) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[A2][0] = sx((c.g[T9][0] as u32).wrapping_add(0x1));
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x0030f6a0);
                        }
                        continue 'l_30f6a0;
                    } else {
                        break 'b_30ffcc;
                    }
                }
            }
        }
        'b_3100ec: {
            c.cycles += 3;
            c.g[V0][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x8));
            let t = (c.g[V0][0] as i64) <= 0;
            c.g[T1][0] = 0u64;
            if t {
                break 'b_3100ec;
            } else {
                c.cycles += 2;
                c.g[S1][0] = 0x58;
                c.mult(0, 3, 9, 17);
                'l_30ffe0: loop {
                    'b_310090: {
                        c.cycles += 8;
                        c.g[A1][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0xc));
                        c.g[T0][0] = 0u64;
                        c.g[S0][0] = sx((c.g[T1][0] as u32).wrapping_add(0x1));
                        c.g[A2][0] = c.g[A1][0];
                        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A1][0] as u32));
                        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x44));
                        let t = (c.g[V0][0] as i64) <= 0;
                        c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x38));
                        if t {
                            break 'b_310090;
                        } else {
                            c.cycles += 6;
                            c.g[V0][0] = 0x58;
                            c.g[A3][0] = sx((c.g[A0][0] as u32).wrapping_add(0x30));
                            c.mult(0, 10, 9, 2);
                            c.g[T4][0] = sx(frame.at(c, 0x720));
                            c.g[T3][0] = sx(frame.at(c, 0x620));
                            'l_310018: loop {
                                'b_310050: {
                                    c.cycles += 8;
                                    c.g[V0][0] =
                                        sx((c.g[T2][0] as u32).wrapping_add(c.g[A1][0] as u32));
                                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4));
                                    c.g[A2][0] =
                                        sx((c.g[T0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                                    c.g[A1][0] = sx((c.g[A2][0] as u32) << 2);
                                    c.g[V0][0] =
                                        sx((c.g[T4][0] as u32).wrapping_add(c.g[A1][0] as u32));
                                    c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                                    let t = c.g[V1][0] != 0u64;
                                    c.g[V0][0] =
                                        sx((c.g[T3][0] as u32).wrapping_add(c.g[A1][0] as u32));
                                    if t {
                                        break 'b_310050;
                                    } else {
                                        c.cycles += 6;
                                        c.g[V0][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x24));
                                        c.g[V1][0] = sx((c.g[A2][0] as u32) << 4);
                                        c.lq(4, (c.g[A3][0] as u32).wrapping_sub(0x10));
                                        c.g[V1][0] =
                                            sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                        c.sq(4, c.g[V1][0] as u32);
                                        c.g[V0][0] =
                                            sx((c.g[T3][0] as u32).wrapping_add(c.g[A1][0] as u32));
                                        break 'b_310050;
                                    }
                                }
                                'b_310074: {
                                    c.cycles += 3;
                                    c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                                    if c.g[V1][0] != 0u64 {
                                        c.g[A1][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0xc));
                                        break 'b_310074;
                                    } else {
                                        c.cycles += 6;
                                        c.g[V0][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x28));
                                        c.g[V1][0] = sx((c.g[A2][0] as u32) << 4);
                                        c.lq(4, c.g[A3][0] as u32);
                                        c.g[V1][0] =
                                            sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                        c.sq(4, c.g[V1][0] as u32);
                                        c.g[A1][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0xc));
                                        break 'b_310074;
                                    }
                                }
                                c.cycles += 7;
                                c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_add(0x1));
                                c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x50));
                                c.g[V1][0] =
                                    sx((c.g[T2][0] as u32).wrapping_add(c.g[A1][0] as u32));
                                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x44));
                                c.g[V0][0] = ((c.g[T0][0] as i64) < (c.g[V0][0] as i64)) as u64;
                                let t = c.g[V0][0] != 0u64;
                                c.g[A2][0] = c.g[A1][0];
                                if t {
                                    if event_due(c) {
                                        deliver_event_here(c, 0x00310018);
                                    }
                                    continue 'l_310018;
                                } else {
                                    break 'b_310090;
                                }
                            }
                        }
                    }
                    'b_3100dc: {
                        'b_3100d8: {
                            c.cycles += 5;
                            c.mult(0, 2, 9, 17);
                            c.g[A2][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A2][0] as u32));
                            c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0xc));
                            let t = (c.g[V0][0] as i64) < 0;
                            c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                            if t {
                                break 'b_3100d8;
                            } else {
                                c.cycles += 5;
                                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(sp(c)));
                                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x820));
                                c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                                if c.g[V1][0] != 0u64 {
                                    c.g[V0][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x8));
                                    break 'b_3100dc;
                                } else {
                                    c.cycles += 8;
                                    c.g[A0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                                    c.g[A1][0] = 0u64;
                                    c.g[A2][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x4c));
                                    c.g[V0][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x3c));
                                    c.g[A0][0] = sx((c.g[A0][0] as u32) << 2);
                                    c.g[A2][0] = sx((c.g[A2][0] as u32) << 2);
                                    c.g[RA][0] = sx(0x003100d8);
                                    c.g[A0][0] =
                                        sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                    call_ptr(c, 0x003e6448, 0x003100d8)?;
                                    break 'b_3100d8;
                                }
                            }
                        }
                        c.cycles += 1;
                        c.g[V0][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x8));
                        break 'b_3100dc;
                    }
                    c.cycles += 4;
                    c.g[T1][0] = c.g[S0][0];
                    c.g[V0][0] = ((c.g[T1][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.mult(0, 3, 9, 17);
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x0030ffe0);
                        }
                        continue 'l_30ffe0;
                    } else {
                        break 'b_3100ec;
                    }
                }
            }
        }
        c.cycles += 13;
        frame.restore(c, 16, 0x4de0);
        frame.restore(c, 17, 0x4dd0);
        frame.restore(c, 18, 0x4dc0);
        frame.restore(c, 19, 0x4db0);
        frame.restore(c, 20, 0x4da0);
        frame.restore(c, 21, 0x4d90);
        frame.restore(c, 22, 0x4d80);
        frame.restore(c, 23, 0x4d70);
        frame.restore(c, 30, 0x4d60);
        frame.restore_ra(c, 0x4d50);
        frame.restore_fpr(c, 20, 0x4df0);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Rider model.

// ---------------------------------------------------------------------------
// Rider model.

pub(crate) mod sample_part_xf {

    // RiderModel: +0xc bones (0x58 bytes), +0x1c bone index per part, +0x20
    // first curve per curve slot.
}

// ---------------------------------------------------------------------------
// 0x00310ea8 RiderModel_SaveState

// ------------------------------------------------------ RiderModel_FindBone

// ------------------------------------------------- RiderModel_LoadVariant

/// `void RiderModel_Setup(RiderModel* self, int a1)` (0x30dbd0, DevvyDont:
/// `cAnimModel_compile`): finish a rider model after its parts were loaded.
/// Shrinks the part array to its count, sorts the parts, hands out mask bits and
/// matrix slots, allocates the matrix / index tables, registers the shape banks
/// with the graphics manager, compiles every part mesh for the four LOD channels
/// through the graphics manager's vtable (kept in `+0x40..`, `+0x44..`, `+0x80..`),
/// and builds the rest-pose matrices.
///
/// Fields: `+0` capacity, `+4` LOD count, `+8` part count, `+0xc` parts (0x58
/// each: `+0` index, `+4` bit offset, `+8` mesh offset, `+0xc` mesh slot, `+0x10`
/// mask, `+0x38` node array (0x50 each), `+0x44` node count, `+0x4c` mesh count),
/// `+0x14` max part index, `+0x18` the argument, `+0x1c`/`+0x20` index tables,
/// `+0x2c/+0x30/+0x34/+0x38` matrix arrays, `+0x60/+0x64` shape banks.
///
/// The body is a register-exact transcription of the generated control flow
/// (a goto-structured compiler output with many shared tails); calls go through
/// `call_ptr` and every unwind check is kept.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_variables,
    unused_labels,
    unused_parens,
    unused_mut
)]
pub fn rider_model_setup(c: &mut Cpu) {
    guest(c, |c| {
        // Prologue; shrink the part array to its count when count < capacity.
        'b_30dce0: {
            c.cycles += 21;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x31c0));
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x31a0));
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x3190));
            c.g[S1][0] = c.g[A0][0];
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x3180));
            c.g[S2][0] = 0x310000;
            c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x3170));
            c.g[S3][0] = 0x490000;
            c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x3130));
            c.g[S4][0] = 0x490000;
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x31b0));
            c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x3160));
            c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x3150));
            c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x3140));
            c.sd((c.g[SP][0] as u32).wrapping_add(0x3120), c.g[RA][0]);
            c.sw((c.g[S1][0] as u32).wrapping_add(0x18), c.g[A1][0]);
            c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
            c.g[V0][0] = c.lw((c.g[S1][0] as u32));
            c.g[V0][0] = ((c.g[V1][0] as i64) < (c.g[V0][0] as i64)) as u64;
            let t = c.g[V0][0] == 0u64;
            c.g[FP][0] = 0x490000;
            if t {
                break 'b_30dce0;
            } else {
                'b_30dccc: {
                    c.cycles += 13;
                    c.g[A0][0] = 0x58;
                    c.g[A1][0] = 0x490000;
                    c.mult(0, 0, 3, 4);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x6390));
                    c.g[S0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                    c.g[A2][0] = 0u64;
                    c.g[A0][0] = c.lo[0];
                    c.g[A3][0] = 0u64;
                    call_ptr(c, 0x00317e30, 0x0030dc48)?;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[A0][0] = 0u64;
                    let t = (c.g[V1][0] as i64) <= 0;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0xc), c.g[V0][0]);
                    if t {
                        break 'b_30dccc;
                    } else {
                        c.cycles += 2;
                        c.g[A2][0] = 0x58;
                        c.mult(0, 2, 4, 6);
                        'l_30dc60: loop {
                            c.cycles += 5;
                            c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                            c.g[A1][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                            c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add((c.g[S0][0] as u32)));
                            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add((c.g[V1][0] as u32)));
                            c.g[V1][0] = sx((c.g[A0][0] as u32).wrapping_add(0x40));
                            'l_30dc74: loop {
                                c.cycles += 11;
                                c.g[A3][0] = c.ld((c.g[A0][0] as u32));
                                c.g[T0][0] = c.ld((c.g[A0][0] as u32).wrapping_add(0x8));
                                c.g[T1][0] = c.ld((c.g[A0][0] as u32).wrapping_add(0x10));
                                c.g[T2][0] = c.ld((c.g[A0][0] as u32).wrapping_add(0x18));
                                c.sd((c.g[V0][0] as u32), c.g[A3][0]);
                                c.sd((c.g[V0][0] as u32).wrapping_add(0x8), c.g[T0][0]);
                                c.sd((c.g[V0][0] as u32).wrapping_add(0x10), c.g[T1][0]);
                                c.sd((c.g[V0][0] as u32).wrapping_add(0x18), c.g[T2][0]);
                                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x20));
                                let t = c.g[A0][0] != c.g[V1][0];
                                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x20));
                                if t {
                                    if event_due(c) {
                                        deliver_event_here(c, 0x0030dc74);
                                    }
                                    continue 'l_30dc74;
                                } else {
                                    c.cycles += 11;
                                    c.g[T4][0] = c.ld((c.g[A0][0] as u32));
                                    c.g[V1][0] = c.ld((c.g[A0][0] as u32).wrapping_add(0x8));
                                    c.g[A3][0] = c.ld((c.g[A0][0] as u32).wrapping_add(0x10));
                                    c.sd((c.g[V0][0] as u32), c.g[T4][0]);
                                    c.sd((c.g[V0][0] as u32).wrapping_add(0x8), c.g[V1][0]);
                                    c.sd((c.g[V0][0] as u32).wrapping_add(0x10), c.g[A3][0]);
                                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                                    c.g[A0][0] = c.g[A1][0];
                                    c.g[V0][0] = ((c.g[A0][0] as i64) < (c.g[V0][0] as i64)) as u64;
                                    let t = c.g[V0][0] != 0u64;
                                    c.mult(0, 2, 4, 6);
                                    if t {
                                        if event_due(c) {
                                            deliver_event_here(c, 0x0030dc60);
                                        }
                                        continue 'l_30dc60;
                                    } else {
                                        break 'b_30dccc;
                                    }
                                }
                            }
                        }
                    }
                }
                c.cycles += 3;
                c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                let t = c.g[S0][0] == 0u64;
                c.sw((c.g[S1][0] as u32), c.g[V0][0]);
                if t {
                    break 'b_30dce0;
                } else {
                    c.cycles += 2;
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x00317e98, 0x0030dce0)?;
                    break 'b_30dce0;
                }
            }
        }
        // Sort the parts (qsort, RiderModel_CompareInt), size the part-index tables and
        // give every part its bit range in the 64-bit mask.
        'b_30de8c: {
            c.cycles += 56;
            c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
            c.g[A3][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x2470));
            c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
            c.g[A2][0] = 0x58;
            c.sw((c.g[SP][0] as u32).wrapping_add(0x30f4), 0u64);
            c.g[S0][0] = 0u64;
            call_ptr(c, 0x00418ef8, 0x0030dcfc)?;
            c.g[S5][0] = sx((c.g[S1][0] as u32).wrapping_add(0x30));
            c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
            c.g[V0][0] = 0x58;
            c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
            c.g[T1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x24));
            c.mult(0, 3, 3, 2);
            c.g[T2][0] = sx((c.g[S1][0] as u32).wrapping_add(0x28));
            c.g[T4][0] = sx((c.g[S1][0] as u32).wrapping_add(0x38));
            c.sw((c.g[SP][0] as u32).wrapping_add(0x3104), c.g[T1][0]);
            c.sw((c.g[SP][0] as u32).wrapping_add(0x3108), c.g[T2][0]);
            c.g[A3][0] = 0u64;
            c.sw((c.g[SP][0] as u32).wrapping_add(0x3114), c.g[T4][0]);
            c.g[A2][0] = 0x100;
            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add((c.g[A0][0] as u32)));
            c.g[A1][0] = sx((c.g[S3][0] as u32).wrapping_sub(0x6370));
            c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_sub(0x58));
            c.g[S6][0] = sx((c.g[S1][0] as u32).wrapping_add(0x34));
            c.g[S7][0] = sx((c.g[S1][0] as u32).wrapping_add(0x2c));
            c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
            c.sw((c.g[S1][0] as u32).wrapping_add(0x14), c.g[V0][0]);
            c.g[A0][0] = sx((c.g[A0][0] as u32) << 2);
            call_ptr(c, 0x00317e30, 0x0030dd54)?;
            c.sw((c.g[SP][0] as u32).wrapping_add(0x30f8), c.g[V0][0]);
            c.g[A1][0] = 0xffffffffffff0000;
            c.g[A1][0] = c.g[A1][0] | 0xffff;
            c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x14));
            c.g[A0][0] = c.g[V0][0];
            c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x1));
            c.g[A2][0] = sx((c.g[A2][0] as u32) << 2);
            call_ptr(c, 0x003e6448, 0x0030dd74)?;
            c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x14));
            c.g[A2][0] = 0u64;
            c.g[A3][0] = 0u64;
            c.g[A1][0] = sx((c.g[S4][0] as u32).wrapping_sub(0x6360));
            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
            c.g[A0][0] = sx((c.g[A0][0] as u32) << 2);
            call_ptr(c, 0x00317e30, 0x0030dd90)?;
            c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x14));
            c.g[A1][0] = 0xffffffffffff0000;
            c.g[A0][0] = c.g[V0][0];
            c.sw((c.g[S1][0] as u32).wrapping_add(0x1c), c.g[V0][0]);
            c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x1));
            c.g[A1][0] = c.g[A1][0] | 0xffff;
            c.g[A2][0] = sx((c.g[A2][0] as u32) << 2);
            call_ptr(c, 0x003e6448, 0x0030ddb0)?;
            c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
            c.g[T0][0] = 0u64;
            let t = (c.g[V0][0] as i64) <= 0;
            c.g[A3][0] = 0u64;
            if t {
                break 'b_30de8c;
            } else {
                c.cycles += 4;
                c.g[T1][0] = 0x40;
                c.g[T3][0] = 0xffffffffffffffff;
                c.g[T2][0] = 0xffffffffffffffff;
                c.g[A2][0] = 0u64;
                'l_30ddd0: loop {
                    'b_30de78: {
                        'b_30de74: {
                            c.cycles += 38;
                            c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                            c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x30f4));
                            c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add((c.g[A0][0] as u32)));
                            c.g[T4][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x30f4));
                            c.g[A1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x44));
                            c.g[V1][0] = sx((c.g[T1][0] as u32).wrapping_sub((c.g[V0][0] as u32)));
                            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub((c.g[A1][0] as u32)));
                            c.g[V0][0] = sx((c.g[T1][0] as u32).wrapping_sub((c.g[A1][0] as u32)));
                            c.g[V1][0] = c.g[T3][0] << (c.g[V1][0] & 63);
                            c.g[V1][0] = c.g[V1][0] >> (c.g[V0][0] & 63);
                            c.g[V1][0] = c.g[V1][0] << (c.g[T4][0] & 63);
                            c.sd((c.g[A0][0] as u32).wrapping_add(0x10), c.g[V1][0]);
                            c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                            c.g[V0][0] = sx((c.g[A2][0] as u32).wrapping_add((c.g[V0][0] as u32)));
                            c.sw((c.g[V0][0] as u32).wrapping_add(0x4), c.g[T4][0]);
                            c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                            c.g[V1][0] = sx((c.g[A2][0] as u32).wrapping_add((c.g[V1][0] as u32)));
                            c.sw((c.g[V1][0] as u32).wrapping_add(0x8), c.g[S0][0]);
                            c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                            c.g[T4][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x30f8));
                            c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add((c.g[A0][0] as u32)));
                            c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x1c));
                            c.g[V0][0] = c.lw((c.g[A0][0] as u32));
                            c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add((c.g[T4][0] as u32)));
                            c.g[T4][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x30f4));
                            c.sw((c.g[V0][0] as u32), c.g[T4][0]);
                            c.g[T4][0] = sx((c.g[T4][0] as u32).wrapping_add((c.g[A1][0] as u32)));
                            c.sw((c.g[SP][0] as u32).wrapping_add(0x30f4), c.g[T4][0]);
                            c.g[V0][0] = c.lw((c.g[A0][0] as u32));
                            c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add((c.g[V1][0] as u32)));
                            c.sw((c.g[V0][0] as u32), c.g[A3][0]);
                            c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                            c.g[V1][0] = sx((c.g[A2][0] as u32).wrapping_add((c.g[V1][0] as u32)));
                            c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4c));
                            let t = (c.g[V0][0] as i64) <= 0;
                            c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add((c.g[V0][0] as u32)));
                            if t {
                                break 'b_30de74;
                            } else {
                                c.cycles += 3;
                                c.sw((c.g[V1][0] as u32).wrapping_add(0xc), c.g[T0][0]);
                                let t = true;
                                c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_add(0x1));
                                if t {
                                    break 'b_30de78;
                                } else {
                                    break 'b_30de74;
                                }
                            }
                        }
                        c.cycles += 1;
                        c.sw((c.g[V1][0] as u32).wrapping_add(0xc), c.g[T2][0]);
                        break 'b_30de78;
                    }
                    c.cycles += 5;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x1));
                    c.g[V0][0] = ((c.g[A3][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x58));
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x0030ddd0);
                        }
                        continue 'l_30ddd0;
                    } else {
                        break 'b_30de8c;
                    }
                }
            }
        }
        // Mask of all used bits (+0x150), totals.
        'b_30df28: {
            c.cycles += 14;
            c.sd((c.g[S1][0] as u32).wrapping_add(0x150), 0u64);
            c.g[A3][0] = 0u64;
            c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
            c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x30f4));
            c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x30f4));
            c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x30f4));
            c.g[V1][0] = sx((c.g[V1][0] as u32) << 6);
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1));
            c.sw((c.g[SP][0] as u32).wrapping_add(0x3118), c.g[V1][0]);
            c.sw((c.g[SP][0] as u32).wrapping_add(0x310c), c.g[A1][0]);
            c.g[S2][0] = sx((c.g[A2][0] as u32) << 5);
            c.g[S3][0] = sx((c.g[A2][0] as u32) << 4);
            let t = (c.g[V0][0] as i64) <= 0;
            c.g[S4][0] = sx((c.g[A2][0] as u32) << 2);
            if t {
                break 'b_30df28;
            } else {
                c.cycles += 3;
                c.g[T0][0] = 0x1;
                c.g[A2][0] = 0u64;
                'l_30ded0: loop {
                    'b_30df00: {
                        c.cycles += 5;
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                        c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add((c.g[V0][0] as u32)));
                        c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x4c));
                        let t = c.g[V1][0] == 0u64;
                        c.g[T1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x30f4));
                        if t {
                            break 'b_30df00;
                        } else {
                            c.cycles += 7;
                            c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0xc));
                            c.g[V1][0] = c.ld((c.g[A0][0] as u32).wrapping_add(0x10));
                            c.g[V0][0] = sx((c.g[T1][0] as u32).wrapping_add((c.g[V0][0] as u32)));
                            c.g[V0][0] = c.g[T0][0] << (c.g[V0][0] & 63);
                            c.g[V1][0] = c.g[V1][0] | c.g[V0][0];
                            c.sd((c.g[A0][0] as u32).wrapping_add(0x10), c.g[V1][0]);
                            c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                            break 'b_30df00;
                        }
                    }
                    c.cycles += 10;
                    c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x1));
                    c.g[A0][0] = c.ld((c.g[S1][0] as u32).wrapping_add(0x150));
                    c.g[V0][0] = sx((c.g[A2][0] as u32).wrapping_add((c.g[V0][0] as u32)));
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[A1][0] = c.ld((c.g[V0][0] as u32).wrapping_add(0x10));
                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x58));
                    c.g[V1][0] = ((c.g[A3][0] as i64) < (c.g[V1][0] as i64)) as u64;
                    c.g[A0][0] = c.g[A0][0] | c.g[A1][0];
                    let t = c.g[V1][0] != 0u64;
                    c.sd((c.g[S1][0] as u32).wrapping_add(0x150), c.g[A0][0]);
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x0030ded0);
                        }
                        continue 'l_30ded0;
                    } else {
                        break 'b_30df28;
                    }
                }
            }
        }
        // Matrix arrays (+0x30, +0x34, +0x2c), initialised to identity.
        'b_30df64: {
            c.cycles += 13;
            c.sd((c.g[S1][0] as u32).wrapping_add(0x158), 0u64);
            c.g[A1][0] = sx((c.g[FP][0] as u32).wrapping_sub(0x6350));
            c.g[A2][0] = 0u64;
            c.g[A3][0] = 0u64;
            c.g[T2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x30f4));
            c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3118));
            c.sw((c.g[S1][0] as u32).wrapping_add(0x10), c.g[T2][0]);
            call_ptr(c, 0x00317e30, 0x0030df48)?;
            c.g[A0][0] = c.g[V0][0];
            c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x310c));
            c.g[V0][0] = 0xffffffffffffffff;
            if c.g[V1][0] == c.g[V0][0] {
                c.sw((c.g[S5][0] as u32), c.g[A0][0]);
                break 'b_30df64;
            } else {
                c.cycles += 2;
                c.sw((c.g[S5][0] as u32), c.g[A0][0]);
                break 'b_30df64;
            }
        }
        'b_30df94: {
            c.cycles += 10;
            c.g[A1][0] = sx((c.g[FP][0] as u32).wrapping_sub(0x6350));
            c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3118));
            c.g[A2][0] = 0u64;
            c.g[A3][0] = 0u64;
            call_ptr(c, 0x00317e30, 0x0030df78)?;
            c.g[A0][0] = c.g[V0][0];
            c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x310c));
            c.g[V0][0] = 0xffffffffffffffff;
            if c.g[V1][0] == c.g[V0][0] {
                c.sw((c.g[S6][0] as u32), c.g[A0][0]);
                break 'b_30df94;
            } else {
                c.cycles += 2;
                c.sw((c.g[S6][0] as u32), c.g[A0][0]);
                break 'b_30df94;
            }
        }
        'b_30dfc4: {
            c.cycles += 11;
            c.g[T4][0] = 0x490000;
            c.g[A0][0] = c.g[S2][0];
            c.g[A1][0] = sx((c.g[T4][0] as u32).wrapping_sub(0x6340));
            c.g[A2][0] = 0u64;
            c.g[A3][0] = 0u64;
            call_ptr(c, 0x00317e30, 0x0030dfac)?;
            c.g[A0][0] = c.g[V0][0];
            c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x310c));
            c.g[V0][0] = 0xffffffffffffffff;
            if c.g[V1][0] == c.g[V0][0] {
                c.sw((c.g[S7][0] as u32), c.g[A0][0]);
                break 'b_30dfc4;
            } else {
                c.cycles += 1;
                c.sw((c.g[S7][0] as u32), c.g[A0][0]);
                break 'b_30dfc4;
            }
        }
        'b_30e060: {
            c.cycles += 3;
            c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x30f4));
            let t = (c.g[V0][0] as i64) <= 0;
            c.g[A2][0] = 0u64;
            if t {
                break 'b_30e060;
            } else {
                c.cycles += 4;
                c.g[V0][0] = 0x500000;
                c.g[V1][0] = 0x500000;
                c.g[T0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0xe60));
                c.g[A3][0] = sx((c.g[V1][0] as u32).wrapping_sub(0xdd0));
                'l_30dfe0: loop {
                    c.cycles += 32;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x30));
                    c.g[A0][0] = sx((c.g[A2][0] as u32) << 6);
                    c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add((c.g[V0][0] as u32)));
                    c.lqc2(1, (c.g[T0][0] as u32));
                    c.lqc2(2, (c.g[T0][0] as u32).wrapping_add(0x10));
                    c.lqc2(3, (c.g[T0][0] as u32).wrapping_add(0x20));
                    c.lqc2(4, (c.g[T0][0] as u32).wrapping_add(0x30));
                    c.sqc2(1, (c.g[V0][0] as u32));
                    c.sqc2(2, (c.g[V0][0] as u32).wrapping_add(0x10));
                    c.sqc2(3, (c.g[V0][0] as u32).wrapping_add(0x20));
                    c.sqc2(4, (c.g[V0][0] as u32).wrapping_add(0x30));
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x34));
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add((c.g[V1][0] as u32)));
                    c.lqc2(1, (c.g[T0][0] as u32));
                    c.lqc2(2, (c.g[T0][0] as u32).wrapping_add(0x10));
                    c.lqc2(3, (c.g[T0][0] as u32).wrapping_add(0x20));
                    c.lqc2(4, (c.g[T0][0] as u32).wrapping_add(0x30));
                    c.sqc2(1, (c.g[A0][0] as u32));
                    c.sqc2(2, (c.g[A0][0] as u32).wrapping_add(0x10));
                    c.sqc2(3, (c.g[A0][0] as u32).wrapping_add(0x20));
                    c.sqc2(4, (c.g[A0][0] as u32).wrapping_add(0x30));
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x2c));
                    c.g[V1][0] = sx((c.g[A2][0] as u32) << 5);
                    c.lq(4, (c.g[A3][0] as u32));
                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x1));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add((c.g[V0][0] as u32)));
                    c.g[T1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x30f4));
                    c.sq(4, (c.g[V1][0] as u32));
                    c.g[A1][0] = ((c.g[A2][0] as i64) < (c.g[T1][0] as i64)) as u64;
                    c.lq(2, (c.g[A3][0] as u32).wrapping_add(0x10));
                    let t = c.g[A1][0] != 0u64;
                    c.sq(2, (c.g[V1][0] as u32).wrapping_add(0x10));
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x0030dfe0);
                        }
                        continue 'l_30dfe0;
                    } else {
                        break 'b_30e060;
                    }
                }
            }
        }
        'b_30e0ac: {
            c.cycles += 11;
            c.g[T2][0] = 0x490000;
            c.g[A0][0] = c.g[S3][0];
            c.g[A1][0] = sx((c.g[T2][0] as u32).wrapping_sub(0x6330));
            c.g[A2][0] = 0u64;
            c.g[A3][0] = 0u64;
            call_ptr(c, 0x00317e30, 0x0030e078)?;
            c.g[A0][0] = c.g[V0][0];
            c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x310c));
            c.g[V0][0] = 0xffffffffffffffff;
            let t = c.g[V1][0] == c.g[V0][0];
            c.g[T4][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3104));
            if t {
                break 'b_30e0ac;
            } else {
                c.cycles += 1;
                'l_30e090: loop {
                    c.cycles += 7;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x1));
                    let t = c.g[V1][0] != c.g[V0][0];
                    c.g[T4][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3104));
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x0030e090);
                        }
                        continue 'l_30e090;
                    } else {
                        break 'b_30e0ac;
                    }
                }
            }
        }
        'b_30e0e4: {
            c.cycles += 12;
            c.g[V0][0] = 0x490000;
            c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x6320));
            c.g[A2][0] = 0u64;
            c.sw((c.g[T4][0] as u32), c.g[A0][0]);
            c.g[A3][0] = 0u64;
            c.g[A0][0] = c.g[S3][0];
            call_ptr(c, 0x00317e30, 0x0030e0c8)?;
            c.g[A0][0] = c.g[V0][0];
            c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x310c));
            c.g[V0][0] = 0xffffffffffffffff;
            if c.g[V1][0] == c.g[V0][0] {
                c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3108));
                break 'b_30e0e4;
            } else {
                c.cycles += 2;
                c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3108));
                break 'b_30e0e4;
            }
        }
        'b_30e1a8: {
            c.cycles += 12;
            c.g[A2][0] = 0x490000;
            c.g[A1][0] = sx((c.g[A2][0] as u32).wrapping_sub(0x6310));
            c.g[A3][0] = 0u64;
            c.sw((c.g[V1][0] as u32), c.g[A0][0]);
            c.g[A2][0] = 0u64;
            c.g[A0][0] = c.g[S4][0];
            call_ptr(c, 0x00317e30, 0x0030e100)?;
            c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
            c.g[T1][0] = 0u64;
            c.sw((c.g[S1][0] as u32).wrapping_add(0x20), c.g[V0][0]);
            let t = (c.g[V1][0] as i64) <= 0;
            c.g[A0][0] = 0u64;
            if t {
                break 'b_30e1a8;
            } else {
                c.cycles += 3;
                c.g[T6][0] = 0x58;
                c.g[T5][0] = 0x58;
                c.mult(0, 2, 4, 14);
                'l_30e120: loop {
                    'b_30e194: {
                        c.cycles += 7;
                        c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                        c.g[T0][0] = 0u64;
                        c.g[T4][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add((c.g[V1][0] as u32)));
                        c.g[T2][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x44));
                        let t = (c.g[T2][0] as i64) <= 0;
                        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x38));
                        if t {
                            break 'b_30e194;
                        } else {
                            c.cycles += 3;
                            c.mult(0, 11, 4, 13);
                            c.g[A3][0] = sx((c.g[V1][0] as u32).wrapping_add(0x14));
                            'l_30e148: loop {
                                c.cycles += 19;
                                c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                                c.g[A2][0] = sx((c.g[T1][0] as u32).wrapping_add(0x3));
                                c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x20));
                                c.g[V1][0] =
                                    sx((c.g[T3][0] as u32).wrapping_add((c.g[V1][0] as u32)));
                                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                                c.g[V0][0] =
                                    sx((c.g[V0][0] as u32).wrapping_add((c.g[T0][0] as u32)));
                                c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                                c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_add(0x1));
                                c.g[V0][0] =
                                    sx((c.g[V0][0] as u32).wrapping_add((c.g[A0][0] as u32)));
                                c.g[A1][0] = ((c.g[T0][0] as i64) < (c.g[T2][0] as i64)) as u64;
                                c.sw((c.g[V0][0] as u32), c.g[T1][0]);
                                c.g[V1][0] = c.lhu((c.g[A3][0] as u32));
                                c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x50));
                                c.g[A0][0] = c.g[V1][0] & 0x1;
                                if c.g[A0][0] != 0 {
                                    c.g[T1][0] = c.g[A2][0];
                                }
                                c.g[V1][0] = c.g[V1][0] & 0x2;
                                c.g[V0][0] = sx((c.g[T1][0] as u32).wrapping_add(0x3));
                                let t = c.g[A1][0] != 0u64;
                                if c.g[V1][0] != 0 {
                                    c.g[T1][0] = c.g[V0][0];
                                }
                                if t {
                                    if event_due(c) {
                                        deliver_event_here(c, 0x0030e148);
                                    }
                                    continue 'l_30e148;
                                } else {
                                    break 'b_30e194;
                                }
                            }
                        }
                    }
                    c.cycles += 5;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[A0][0] = c.g[T4][0];
                    c.g[V0][0] = ((c.g[A0][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.mult(0, 2, 4, 14);
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x0030e120);
                        }
                        continue 'l_30e120;
                    } else {
                        break 'b_30e1a8;
                    }
                }
            }
        }
        // Per-part-mesh tables (+0x3c).
        'b_30e1c8: {
            c.cycles += 2;
            let t = c.g[S0][0] == 0u64;
            c.g[A1][0] = 0x490000;
            if t {
                break 'b_30e1c8;
            } else {
                c.cycles += 6;
                c.g[A0][0] = sx((c.g[S0][0] as u32) << 2);
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x62f8));
                c.g[A2][0] = 0u64;
                c.g[A3][0] = 0u64;
                call_ptr(c, 0x00317e30, 0x0030e1c4)?;
                c.sw((c.g[S1][0] as u32).wrapping_add(0x3c), c.g[V0][0]);
                break 'b_30e1c8;
            }
        }
        // Register the shape banks and look up their textures (PS2GraphicsMan).
        'b_30e260: {
            'b_30e25c: {
                c.cycles += 3;
                c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x60));
                let t = (c.g[A1][0] as i64) <= 0;
                c.g[S6][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x2a90));
                if t {
                    break 'b_30e25c;
                } else {
                    c.cycles += 7;
                    c.g[A2][0] = sx((c.g[S1][0] as u32).wrapping_add(0x64));
                    c.g[A0][0] = c.g[S6][0];
                    c.g[S5][0] = c.g[A2][0];
                    call_ptr(c, 0x00369890, 0x0030e1e4)?;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x18));
                    if c.g[V0][0] == 0u64 {
                        c.sw((c.g[SP][0] as u32).wrapping_add(0x30f0), 0u64);
                        break 'b_30e260;
                    } else {
                        c.cycles += 3;
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x60));
                        let t = (c.g[V0][0] as i64) <= 0;
                        c.g[V1][0] = 0u64;
                        if t {
                            break 'b_30e25c;
                        } else {
                            c.cycles += 1;
                            c.g[V0][0] = sx((c.g[V1][0] as u32) << 2);
                            'l_30e200: loop {
                                'b_30e248: {
                                    c.cycles += 6;
                                    c.g[S4][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
                                    c.g[A0][0] =
                                        sx((c.g[S5][0] as u32).wrapping_add((c.g[V0][0] as u32)));
                                    c.g[V0][0] = c.lw((c.g[A0][0] as u32));
                                    c.g[S2][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8));
                                    let t = (c.g[S2][0] as i64) <= 0;
                                    c.g[S0][0] = 0u64;
                                    if t {
                                        break 'b_30e248;
                                    } else {
                                        c.cycles += 2;
                                        c.g[S3][0] = c.g[A0][0];
                                        c.g[A0][0] = c.lw((c.g[S3][0] as u32));
                                        'l_30e220: loop {
                                            c.cycles += 10;
                                            c.g[A1][0] = c.g[S0][0];
                                            c.g[A2][0] = c.g[SP][0];
                                            c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                            call_ptr(c, 0x003b3d00, 0x0030e230)?;
                                            c.g[A0][0] = c.g[S6][0];
                                            c.g[A1][0] = c.g[SP][0];
                                            call_ptr(c, 0x003696c8, 0x0030e23c)?;
                                            c.g[V1][0] =
                                                ((c.g[S0][0] as i64) < (c.g[S2][0] as i64)) as u64;
                                            if c.g[V1][0] != 0u64 {
                                                c.g[A0][0] = c.lw((c.g[S3][0] as u32));
                                                if event_due(c) {
                                                    deliver_event_here(c, 0x0030e220);
                                                }
                                                continue 'l_30e220;
                                            } else {
                                                break 'b_30e248;
                                            }
                                        }
                                    }
                                }
                                c.cycles += 5;
                                c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x60));
                                c.g[V1][0] = c.g[S4][0];
                                c.g[V0][0] = ((c.g[V1][0] as i64) < (c.g[V0][0] as i64)) as u64;
                                let t = c.g[V0][0] != 0u64;
                                c.g[V0][0] = sx((c.g[V1][0] as u32) << 2);
                                if t {
                                    if event_due(c) {
                                        deliver_event_here(c, 0x0030e200);
                                    }
                                    continue 'l_30e200;
                                } else {
                                    break 'b_30e25c;
                                }
                            }
                        }
                    }
                }
            }
            c.cycles += 1;
            c.sw((c.g[SP][0] as u32).wrapping_add(0x30f0), 0u64);
            break 'b_30e260;
        }
        c.cycles += 2;
        c.sw((c.g[SP][0] as u32).wrapping_add(0x30fc), 0u64);
        c.g[A0][0] = c.g[S6][0];
        // For each of the 4 LOD channels: compile every part mesh through the graphics
        // manager's vtable and keep the result.
        'l_30e268: loop {
            'b_30e424: {
                c.cycles += 8;
                c.g[S0][0] = 0u64;
                call_ptr(c, 0x003698a0, 0x0030e270)?;
                c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x30fc));
                c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x1));
                c.sw((c.g[SP][0] as u32).wrapping_add(0x3110), c.g[A3][0]);
                c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                let t = (c.g[V0][0] as i64) <= 0;
                c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x30fc));
                if t {
                    break 'b_30e424;
                } else {
                    c.cycles += 4;
                    c.g[T0][0] = sx((c.g[T0][0] as u32) << 3);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x3100), c.g[T0][0]);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x18));
                    'l_30e298: loop {
                        'b_30e414: {
                            'b_30e410: {
                                'b_30e3a4: {
                                    c.cycles += 2;
                                    let t = c.g[V0][0] == 0u64;
                                    c.g[S3][0] = 0u64;
                                    if t {
                                        break 'b_30e3a4;
                                    } else {
                                        c.cycles += 3;
                                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4));
                                        let t = (c.g[V0][0] as i64) <= 0;
                                        c.g[S7][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                        if t {
                                            break 'b_30e410;
                                        } else {
                                            c.cycles += 7;
                                            c.g[T1][0] = 0x58;
                                            c.g[T2][0] =
                                                c.lw((c.g[SP][0] as u32).wrapping_add(0x30fc));
                                            c.mult(0, 21, 16, 9);
                                            c.g[FP][0] = 0xc;
                                            c.g[S4][0] = sx((c.g[T2][0] as u32) << 3);
                                            c.g[V1][0] =
                                                c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                                            'l_30e2c8: loop {
                                                'b_30e388: {
                                                    c.cycles += 10;
                                                    c.g[A0][0] = sx((c.g[S3][0] as u32) << 4);
                                                    c.g[T1][0] = c.g[A0][0];
                                                    c.g[A3][0] = sx((c.g[S5][0] as u32)
                                                        .wrapping_add((c.g[V1][0] as u32)));
                                                    c.g[T0][0] = c.g[V1][0];
                                                    c.g[V0][0] = sx((c.g[A3][0] as u32)
                                                        .wrapping_add((c.g[S4][0] as u32)));
                                                    c.g[V1][0] = c
                                                        .lw((c.g[V0][0] as u32).wrapping_add(0x1c));
                                                    c.g[A0][0] = sx((c.g[A0][0] as u32)
                                                        .wrapping_add((c.g[V1][0] as u32)));
                                                    c.g[A1][0] = c.lw((c.g[A0][0] as u32));
                                                    let t = c.g[A1][0] == 0u64;
                                                    c.g[A2][0] =
                                                        c.lw((c.g[A0][0] as u32).wrapping_add(0x4));
                                                    if t {
                                                        break 'b_30e388;
                                                    } else {
                                                        'b_30e30c: {
                                                            c.cycles += 3;
                                                            c.g[V0][0] = c.lw((c.g[A3][0] as u32)
                                                                .wrapping_add(0xc));
                                                            let t = (c.g[V0][0] as i64) < 0;
                                                            c.g[T2][0] = 0u64;
                                                            if t {
                                                                break 'b_30e30c;
                                                            } else {
                                                                c.cycles += 4;
                                                                c.g[V0][0] = c
                                                                    .lw((c.g[A3][0] as u32)
                                                                        .wrapping_add(0x8));
                                                                c.g[V1][0] = c
                                                                    .lw((c.g[S1][0] as u32)
                                                                        .wrapping_add(0x3c));
                                                                c.g[V0][0] =
                                                                    sx((c.g[V0][0] as u32) << 2);
                                                                c.g[T2][0] = sx((c.g[V1][0]
                                                                    as u32)
                                                                    .wrapping_add(
                                                                        (c.g[V0][0] as u32),
                                                                    ));
                                                                break 'b_30e30c;
                                                            }
                                                        }
                                                        c.cycles += 18;
                                                        c.g[V0][0] = sx((c.g[S5][0] as u32)
                                                            .wrapping_add((c.g[T0][0] as u32)));
                                                        c.g[A3][0] = c.lw((c.g[S6][0] as u32)
                                                            .wrapping_add(0x10d8));
                                                        c.g[V0][0] = sx((c.g[V0][0] as u32)
                                                            .wrapping_add((c.g[S4][0] as u32)));
                                                        c.g[S2][0] =
                                                            sx((c.g[SP][0] as u32)
                                                                .wrapping_add(0x10));
                                                        c.g[V1][0] = c
                                                            .lw((c.g[V0][0] as u32)
                                                                .wrapping_add(0x1c));
                                                        c.g[T0][0] = sx((c.g[SP][0] as u32)
                                                            .wrapping_add(0x30f0));
                                                        c.g[A0][0] = c
                                                            .lh((c.g[A3][0] as u32)
                                                                .wrapping_add(0x368));
                                                        c.g[T3][0] = c
                                                            .lw((c.g[A3][0] as u32)
                                                                .wrapping_add(0x36c));
                                                        c.g[S0][0] = sx((c.g[V1][0] as u32)
                                                            .wrapping_add((c.g[T1][0] as u32)));
                                                        c.g[A3][0] = c.lw((c.g[SP][0] as u32)
                                                            .wrapping_add(0x30f8));
                                                        c.g[A0][0] = sx((c.g[S6][0] as u32)
                                                            .wrapping_add((c.g[A0][0] as u32)));
                                                        let t = c.g[T3][0] as u32;
                                                        c.g[T1][0] = c.g[S2][0];
                                                        call_ptr(c, t, 0x0030e340)?;
                                                        c.g[V0][0] = c.lw((c.g[SP][0] as u32)
                                                            .wrapping_add(0x30f0));
                                                        c.sw(
                                                            (c.g[S0][0] as u32).wrapping_add(0x8),
                                                            c.g[V0][0],
                                                        );
                                                        c.g[A0][0] = c.lw((c.g[SP][0] as u32)
                                                            .wrapping_add(0x30f0));
                                                        let t = c.g[A0][0] == 0u64;
                                                        c.g[T4][0] = 0x490000;
                                                        if t {
                                                            break 'b_30e388;
                                                        } else {
                                                            c.cycles += 13;
                                                            c.mult(0, 4, 4, 30);
                                                            c.g[A1][0] = sx((c.g[T4][0] as u32)
                                                                .wrapping_sub(0x62e8));
                                                            c.g[A2][0] = 0x20000000;
                                                            c.g[A3][0] = 0u64;
                                                            call_ptr(c, 0x00317e30, 0x0030e368)?;
                                                            c.sw(
                                                                (c.g[S0][0] as u32)
                                                                    .wrapping_add(0xc),
                                                                c.g[V0][0],
                                                            );
                                                            c.g[A1][0] = c.g[S2][0];
                                                            c.g[A2][0] = c.lw((c.g[SP][0] as u32)
                                                                .wrapping_add(0x30f0));
                                                            c.mult(0, 0, 6, 30);
                                                            c.g[A2][0] = c.lo[0];
                                                            c.g[A0][0] = c.g[V0][0];
                                                            call_ptr(c, 0x003e6574, 0x0030e384)?;
                                                            c.sw(
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x30f0),
                                                                0u64,
                                                            );
                                                            break 'b_30e388;
                                                        }
                                                    }
                                                }
                                                c.cycles += 5;
                                                c.g[V0][0] =
                                                    c.lw((c.g[S1][0] as u32).wrapping_add(0x4));
                                                c.g[S3][0] =
                                                    sx((c.g[S3][0] as u32).wrapping_add(0x1));
                                                c.g[V0][0] = ((c.g[S3][0] as i64)
                                                    < (c.g[V0][0] as i64))
                                                    as u64;
                                                if c.g[V0][0] != 0u64 {
                                                    c.g[V1][0] =
                                                        c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                                                    if event_due(c) {
                                                        deliver_event_here(c, 0x0030e2c8);
                                                    }
                                                    continue 'l_30e2c8;
                                                } else {
                                                    c.cycles += 2;
                                                    let t = true;
                                                    c.g[V0][0] =
                                                        c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                                                    if t {
                                                        break 'b_30e414;
                                                    } else {
                                                        break 'b_30e3a4;
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                                c.cycles += 11;
                                c.g[V0][0] = 0x58;
                                c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3100));
                                c.mult(0, 4, 16, 2);
                                c.g[S7][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                                c.g[A0][0] =
                                    sx((c.g[A0][0] as u32).wrapping_add((c.g[V0][0] as u32)));
                                c.g[V1][0] =
                                    sx((c.g[A0][0] as u32).wrapping_add((c.g[A1][0] as u32)));
                                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x1c));
                                c.g[A1][0] = c.lw((c.g[V0][0] as u32));
                                let t = c.g[A1][0] == 0u64;
                                c.g[A2][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4));
                                if t {
                                    break 'b_30e410;
                                } else {
                                    'b_30e3ec: {
                                        c.cycles += 3;
                                        c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0xc));
                                        let t = (c.g[V0][0] as i64) < 0;
                                        c.g[T2][0] = 0u64;
                                        if t {
                                            break 'b_30e3ec;
                                        } else {
                                            c.cycles += 4;
                                            c.g[V0][0] =
                                                c.lw((c.g[A0][0] as u32).wrapping_add(0x8));
                                            c.g[V1][0] =
                                                c.lw((c.g[S1][0] as u32).wrapping_add(0x3c));
                                            c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                                            c.g[T2][0] = sx((c.g[V1][0] as u32)
                                                .wrapping_add((c.g[V0][0] as u32)));
                                            break 'b_30e3ec;
                                        }
                                    }
                                    c.cycles += 9;
                                    c.g[V0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x10d8));
                                    c.g[T0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30f0));
                                    c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x30f8));
                                    c.g[T1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x368));
                                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x36c));
                                    c.g[S7][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                    let t = c.g[V1][0] as u32;
                                    c.g[A0][0] =
                                        sx((c.g[S6][0] as u32).wrapping_add((c.g[A0][0] as u32)));
                                    call_ptr(c, t, 0x0030e410)?;
                                    break 'b_30e410;
                                }
                            }
                            c.cycles += 1;
                            c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                            break 'b_30e414;
                        }
                        c.cycles += 4;
                        c.g[S0][0] = c.g[S7][0];
                        c.g[V0][0] = ((c.g[S0][0] as i64) < (c.g[V0][0] as i64)) as u64;
                        if c.g[V0][0] != 0u64 {
                            c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x18));
                            if event_due(c) {
                                deliver_event_here(c, 0x0030e298);
                            }
                            continue 'l_30e298;
                        } else {
                            break 'b_30e424;
                        }
                    }
                }
            }
            'b_30e494: {
                c.cycles += 3;
                c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x18));
                let t = c.g[V0][0] != 0u64;
                c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3110));
                if t {
                    break 'b_30e494;
                } else {
                    'b_30e490: {
                        c.cycles += 6;
                        c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x30fc));
                        c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x30f0));
                        c.g[V1][0] = sx((c.g[A2][0] as u32) << 3);
                        c.g[V0][0] = sx((c.g[S1][0] as u32).wrapping_add((c.g[V1][0] as u32)));
                        let t = c.g[A0][0] == 0u64;
                        c.sw((c.g[V0][0] as u32).wrapping_add(0x40), c.g[A0][0]);
                        if t {
                            break 'b_30e490;
                        } else {
                            c.cycles += 18;
                            c.g[A3][0] = 0xc;
                            c.g[T0][0] = 0x490000;
                            c.mult(0, 4, 4, 7);
                            c.g[S0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x44));
                            c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add((c.g[V1][0] as u32)));
                            c.g[A1][0] = sx((c.g[T0][0] as u32).wrapping_sub(0x62e8));
                            c.g[A2][0] = 0x20000000;
                            c.g[A3][0] = 0u64;
                            call_ptr(c, 0x00317e30, 0x0030e46c)?;
                            c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x30f0));
                            c.g[A0][0] = c.g[V0][0];
                            c.sw((c.g[S0][0] as u32), c.g[V0][0]);
                            c.g[V0][0] = 0xc;
                            c.mult(0, 0, 6, 2);
                            c.g[A2][0] = c.lo[0];
                            c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                            call_ptr(c, 0x003e6574, 0x0030e48c)?;
                            c.sw((c.g[SP][0] as u32).wrapping_add(0x30f0), 0u64);
                            break 'b_30e490;
                        }
                    }
                    c.cycles += 1;
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3110));
                    break 'b_30e494;
                }
            }
            c.cycles += 7;
            c.g[A0][0] = c.g[S6][0];
            c.sw((c.g[SP][0] as u32).wrapping_add(0x30fc), c.g[V1][0]);
            call_ptr(c, 0x003698a0, 0x0030e4a0)?;
            c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x30fc));
            c.g[V0][0] = ((c.g[A1][0] as i64) < 4i64) as u64;
            let t = c.g[V0][0] != 0u64;
            c.g[A0][0] = c.g[S6][0];
            if t {
                if event_due(c) {
                    deliver_event_here(c, 0x0030e268);
                }
                continue 'l_30e268;
            } else {
                'b_30e4c8: {
                    c.cycles += 3;
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x30f8));
                    if c.g[A2][0] == 0u64 {
                        c.g[A3][0] = 0x490000;
                        break 'b_30e4c8;
                    } else {
                        c.cycles += 3;
                        c.g[A0][0] = c.g[A2][0];
                        call_ptr(c, 0x00317e98, 0x0030e4c4)?;
                        c.g[A3][0] = 0x490000;
                        break 'b_30e4c8;
                    }
                }
                'b_30e50c: {
                    c.cycles += 10;
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3118));
                    c.g[A1][0] = sx((c.g[A3][0] as u32).wrapping_sub(0x62d0));
                    c.g[A2][0] = 0u64;
                    c.g[A3][0] = 0u64;
                    call_ptr(c, 0x00317e30, 0x0030e4dc)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x310c));
                    c.g[V0][0] = 0xffffffffffffffff;
                    let t = c.g[V1][0] == c.g[V0][0];
                    c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3114));
                    if t {
                        break 'b_30e50c;
                    } else {
                        'l_30e4f0: loop {
                            c.cycles += 7;
                            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x1));
                            let t = c.g[V1][0] != c.g[V0][0];
                            c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3114));
                            if t {
                                if event_due(c) {
                                    deliver_event_here(c, 0x0030e4f0);
                                }
                                continue 'l_30e4f0;
                            } else {
                                break 'b_30e50c;
                            }
                        }
                    }
                }
                // Compose the parts' rest matrices with their parents'.
                'b_30e748: {
                    c.cycles += 4;
                    c.sw((c.g[T0][0] as u32), c.g[A0][0]);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    let t = (c.g[V0][0] as i64) <= 0;
                    c.g[A0][0] = 0u64;
                    if t {
                        break 'b_30e748;
                    } else {
                        c.cycles += 3;
                        c.g[S0][0] = 0x58;
                        c.g[T7][0] = 0x58;
                        c.mult(0, 3, 4, 16);
                        'l_30e528: loop {
                            'b_30e734: {
                                c.cycles += 7;
                                c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                                c.g[A3][0] = 0u64;
                                c.g[T6][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                                c.g[V1][0] =
                                    sx((c.g[V1][0] as u32).wrapping_add((c.g[V0][0] as u32)));
                                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x44));
                                let t = (c.g[V0][0] as i64) <= 0;
                                c.g[A1][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x38));
                                if t {
                                    break 'b_30e734;
                                } else {
                                    c.cycles += 7;
                                    c.mult(0, 9, 4, 15);
                                    c.g[A2][0] = sx((c.g[A1][0] as u32).wrapping_add(0x30));
                                    c.g[T5][0] = sx((c.g[SP][0] as u32).wrapping_add(0x3010));
                                    c.g[T0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x3030));
                                    c.g[T4][0] = sx((c.g[SP][0] as u32).wrapping_add(0x3020));
                                    c.g[T3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30b0));
                                    c.g[T2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x3070));
                                    'l_30e560: loop {
                                        'b_30e71c: {
                                            'b_30e6dc: {
                                                c.cycles += 40;
                                                c.lq(2, (c.g[A2][0] as u32).wrapping_sub(0x10));
                                                c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x3010));
                                                c.lq(3, (c.g[A2][0] as u32));
                                                c.sq(3, (c.g[SP][0] as u32).wrapping_add(0x3020));
                                                c.lqc2(4, (c.g[T4][0] as u32));
                                                c.lqc2(3, (c.g[T5][0] as u32));
                                                c.vu0().add(0b1110, 1, 0, Src::Bc(0, W));
                                                c.vu0().add(0b1110, 5, 4, Src::Vec(4));
                                                c.vu0().sub(0b0001, 10, 10, Src::Vec(10));
                                                c.vu0().sub(0b0001, 11, 11, Src::Vec(11));
                                                c.vu0().sub(0b0001, 12, 12, Src::Vec(12));
                                                c.vu0().mul(0b1110, 6, 5, Src::Vec(4));
                                                c.vu0().mul(0b1110, 7, 5, Src::Bc(4, W));
                                                c.vu0().opmula(5, 4);
                                                c.vu0().madd(0b1110, 8, 0, Src::Vec(0));
                                                c.vu0().suba(0b1000, 1, Src::Bc(6, Y));
                                                c.vu0().msub(0b1000, 10, 1, Src::Bc(6, Z));
                                                c.vu0().suba(0b0100, 1, Src::Bc(6, Z));
                                                c.vu0().msub(0b0100, 11, 1, Src::Bc(6, X));
                                                c.vu0().suba(0b0010, 1, Src::Bc(6, X));
                                                c.vu0().msub(0b0010, 12, 1, Src::Bc(6, Y));
                                                c.vu0().adda(0b0100, 0, Src::Bc(8, Z));
                                                c.vu0().madd(0b0100, 10, 1, Src::Bc(7, Z));
                                                c.vu0().adda(0b0010, 0, Src::Bc(8, X));
                                                c.vu0().madd(0b0010, 11, 1, Src::Bc(7, X));
                                                c.vu0().adda(0b0100, 0, Src::Bc(8, X));
                                                c.vu0().msub(0b0100, 12, 1, Src::Bc(7, X));
                                                c.vu0().adda(0b0010, 0, Src::Bc(8, Y));
                                                c.vu0().msub(0b0010, 10, 1, Src::Bc(7, Y));
                                                c.vu0().adda(0b1000, 0, Src::Bc(8, Z));
                                                c.vu0().msub(0b1000, 11, 1, Src::Bc(7, Z));
                                                c.vu0().adda(0b1000, 0, Src::Bc(8, Y));
                                                c.vu0().madd(0b1000, 12, 1, Src::Bc(7, Y));
                                                c.sqc2(3, (c.g[T0][0] as u32).wrapping_add(0x30));
                                                c.sqc2(10, (c.g[T0][0] as u32));
                                                c.sqc2(11, (c.g[T0][0] as u32).wrapping_add(0x10));
                                                c.sqc2(12, (c.g[T0][0] as u32).wrapping_add(0x20));
                                                c.g[A0][0] =
                                                    c.lh((c.g[A2][0] as u32).wrapping_sub(0x1e));
                                                let t = (c.g[A0][0] as i64) < 0;
                                                c.g[A0][0] = sx((c.g[A0][0] as u32) << 6);
                                                if t {
                                                    break 'b_30e6dc;
                                                } else {
                                                    c.cycles += 55;
                                                    c.g[V1][0] =
                                                        c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                                                    c.g[A1][0] = c
                                                        .lw((c.g[S1][0] as u32).wrapping_add(0x38));
                                                    c.g[V1][0] = sx((c.g[T1][0] as u32)
                                                        .wrapping_add((c.g[V1][0] as u32)));
                                                    c.g[V0][0] =
                                                        c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                                                    c.g[A0][0] = sx((c.g[A0][0] as u32)
                                                        .wrapping_add((c.g[A1][0] as u32)));
                                                    c.g[V0][0] = sx((c.g[V0][0] as u32)
                                                        .wrapping_add((c.g[A3][0] as u32)));
                                                    c.lqc2(4, (c.g[A0][0] as u32));
                                                    c.lqc2(
                                                        5,
                                                        (c.g[A0][0] as u32).wrapping_add(0x10),
                                                    );
                                                    c.lqc2(
                                                        6,
                                                        (c.g[A0][0] as u32).wrapping_add(0x20),
                                                    );
                                                    c.lqc2(
                                                        7,
                                                        (c.g[A0][0] as u32).wrapping_add(0x30),
                                                    );
                                                    c.lqc2(8, (c.g[T0][0] as u32));
                                                    c.lqc2(
                                                        9,
                                                        (c.g[T0][0] as u32).wrapping_add(0x10),
                                                    );
                                                    c.lqc2(
                                                        10,
                                                        (c.g[T0][0] as u32).wrapping_add(0x20),
                                                    );
                                                    c.lqc2(
                                                        11,
                                                        (c.g[T0][0] as u32).wrapping_add(0x30),
                                                    );
                                                    c.vu0().mula(0b1111, 4, Src::Bc(8, X));
                                                    c.vu0().madda(0b1111, 5, Src::Bc(8, Y));
                                                    c.vu0().madda(0b1111, 6, Src::Bc(8, Z));
                                                    c.vu0().madd(0b1111, 12, 7, Src::Bc(8, W));
                                                    c.vu0().mula(0b1111, 4, Src::Bc(9, X));
                                                    c.vu0().madda(0b1111, 5, Src::Bc(9, Y));
                                                    c.vu0().madda(0b1111, 6, Src::Bc(9, Z));
                                                    c.vu0().madd(0b1111, 13, 7, Src::Bc(9, W));
                                                    c.vu0().mula(0b1111, 4, Src::Bc(10, X));
                                                    c.vu0().madda(0b1111, 5, Src::Bc(10, Y));
                                                    c.vu0().madda(0b1111, 6, Src::Bc(10, Z));
                                                    c.vu0().madd(0b1111, 14, 7, Src::Bc(10, W));
                                                    c.vu0().mula(0b1111, 4, Src::Bc(11, X));
                                                    c.vu0().madda(0b1111, 5, Src::Bc(11, Y));
                                                    c.vu0().madda(0b1111, 6, Src::Bc(11, Z));
                                                    c.vu0().madd(0b1111, 15, 7, Src::Bc(11, W));
                                                    c.sqc2(12, (c.g[T3][0] as u32));
                                                    c.sqc2(
                                                        13,
                                                        (c.g[T3][0] as u32).wrapping_add(0x10),
                                                    );
                                                    c.sqc2(
                                                        14,
                                                        (c.g[T3][0] as u32).wrapping_add(0x20),
                                                    );
                                                    c.sqc2(
                                                        15,
                                                        (c.g[T3][0] as u32).wrapping_add(0x30),
                                                    );
                                                    c.lqc2(1, (c.g[T3][0] as u32));
                                                    c.lqc2(
                                                        2,
                                                        (c.g[T3][0] as u32).wrapping_add(0x10),
                                                    );
                                                    c.lqc2(
                                                        3,
                                                        (c.g[T3][0] as u32).wrapping_add(0x20),
                                                    );
                                                    c.lqc2(
                                                        4,
                                                        (c.g[T3][0] as u32).wrapping_add(0x30),
                                                    );
                                                    c.sqc2(1, (c.g[T2][0] as u32));
                                                    c.sqc2(
                                                        2,
                                                        (c.g[T2][0] as u32).wrapping_add(0x10),
                                                    );
                                                    c.sqc2(
                                                        3,
                                                        (c.g[T2][0] as u32).wrapping_add(0x20),
                                                    );
                                                    c.sqc2(
                                                        4,
                                                        (c.g[T2][0] as u32).wrapping_add(0x30),
                                                    );
                                                    c.g[V1][0] = c
                                                        .lw((c.g[S1][0] as u32).wrapping_add(0x38));
                                                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 6);
                                                    c.g[V0][0] = sx((c.g[V0][0] as u32)
                                                        .wrapping_add((c.g[V1][0] as u32)));
                                                    c.lqc2(1, (c.g[T2][0] as u32));
                                                    c.lqc2(
                                                        2,
                                                        (c.g[T2][0] as u32).wrapping_add(0x10),
                                                    );
                                                    c.lqc2(
                                                        3,
                                                        (c.g[T2][0] as u32).wrapping_add(0x20),
                                                    );
                                                    c.lqc2(
                                                        4,
                                                        (c.g[T2][0] as u32).wrapping_add(0x30),
                                                    );
                                                    c.sqc2(1, (c.g[V0][0] as u32));
                                                    c.sqc2(
                                                        2,
                                                        (c.g[V0][0] as u32).wrapping_add(0x10),
                                                    );
                                                    c.sqc2(
                                                        3,
                                                        (c.g[V0][0] as u32).wrapping_add(0x20),
                                                    );
                                                    c.sqc2(
                                                        4,
                                                        (c.g[V0][0] as u32).wrapping_add(0x30),
                                                    );
                                                    let t = true;
                                                    c.g[V1][0] =
                                                        c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                                                    if t {
                                                        break 'b_30e71c;
                                                    } else {
                                                        break 'b_30e6dc;
                                                    }
                                                }
                                            }
                                            c.cycles += 16;
                                            c.g[V0][0] =
                                                c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                                            c.g[A0][0] =
                                                c.lw((c.g[S1][0] as u32).wrapping_add(0x38));
                                            c.g[V0][0] = sx((c.g[T1][0] as u32)
                                                .wrapping_add((c.g[V0][0] as u32)));
                                            c.g[V1][0] =
                                                c.lw((c.g[V0][0] as u32).wrapping_add(0x4));
                                            c.g[V1][0] = sx((c.g[V1][0] as u32)
                                                .wrapping_add((c.g[A3][0] as u32)));
                                            c.g[V1][0] = sx((c.g[V1][0] as u32) << 6);
                                            c.g[V1][0] = sx((c.g[V1][0] as u32)
                                                .wrapping_add((c.g[A0][0] as u32)));
                                            c.lqc2(1, (c.g[T0][0] as u32));
                                            c.lqc2(2, (c.g[T0][0] as u32).wrapping_add(0x10));
                                            c.lqc2(3, (c.g[T0][0] as u32).wrapping_add(0x20));
                                            c.lqc2(4, (c.g[T0][0] as u32).wrapping_add(0x30));
                                            c.sqc2(1, (c.g[V1][0] as u32));
                                            c.sqc2(2, (c.g[V1][0] as u32).wrapping_add(0x10));
                                            c.sqc2(3, (c.g[V1][0] as u32).wrapping_add(0x20));
                                            c.sqc2(4, (c.g[V1][0] as u32).wrapping_add(0x30));
                                            c.g[V1][0] =
                                                c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                                            break 'b_30e71c;
                                        }
                                        c.cycles += 6;
                                        c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x1));
                                        c.g[V1][0] =
                                            sx((c.g[T1][0] as u32)
                                                .wrapping_add((c.g[V1][0] as u32)));
                                        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x44));
                                        c.g[V0][0] =
                                            ((c.g[A3][0] as i64) < (c.g[V0][0] as i64)) as u64;
                                        let t = c.g[V0][0] != 0u64;
                                        c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x50));
                                        if t {
                                            if event_due(c) {
                                                deliver_event_here(c, 0x0030e560);
                                            }
                                            continue 'l_30e560;
                                        } else {
                                            break 'b_30e734;
                                        }
                                    }
                                }
                            }
                            c.cycles += 5;
                            c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                            c.g[A0][0] = c.g[T6][0];
                            c.g[V0][0] = ((c.g[A0][0] as i64) < (c.g[V0][0] as i64)) as u64;
                            let t = c.g[V0][0] != 0u64;
                            c.mult(0, 3, 4, 16);
                            if t {
                                if event_due(c) {
                                    deliver_event_here(c, 0x0030e528);
                                }
                                continue 'l_30e528;
                            } else {
                                break 'b_30e748;
                            }
                        }
                    }
                }
                // Normalise the part matrices.
                'b_30e81c: {
                    c.cycles += 3;
                    c.g[T1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x30f4));
                    let t = (c.g[T1][0] as i64) <= 0;
                    c.g[A2][0] = 0u64;
                    if t {
                        break 'b_30e81c;
                    } else {
                        c.cycles += 5;
                        c.g[AT][0] = 0xffffffffbf800000;
                        c.mtc1(1, 4);
                        c.g[A3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x3010));
                        c.g[AT][0] = 0x3f800000;
                        c.mtc1(1, 5);
                        'l_30e768: loop {
                            c.cycles += 45;
                            c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x38));
                            c.g[V1][0] = sx((c.g[A2][0] as u32) << 6);
                            c.g[T2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x30f4));
                            c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x1));
                            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add((c.g[V0][0] as u32)));
                            c.lwc1(3, (c.g[V1][0] as u32).wrapping_add(0x4));
                            c.g[A1][0] = ((c.g[A2][0] as i64) < (c.g[T2][0] as i64)) as u64;
                            c.lwc1(2, (c.g[V1][0] as u32).wrapping_add(0x10));
                            c.swc1(3, (c.g[V1][0] as u32).wrapping_add(0x10));
                            c.lwc1(3, (c.g[V1][0] as u32).wrapping_add(0x8));
                            c.lwc1(1, (c.g[V1][0] as u32).wrapping_add(0x20));
                            c.swc1(3, (c.g[V1][0] as u32).wrapping_add(0x20));
                            c.lwc1(3, (c.g[V1][0] as u32).wrapping_add(0x18));
                            c.lwc1(0, (c.g[V1][0] as u32).wrapping_add(0x24));
                            c.lq(2, (c.g[V1][0] as u32).wrapping_add(0x30));
                            c.swc1(2, (c.g[V1][0] as u32).wrapping_add(0x4));
                            c.swc1(1, (c.g[V1][0] as u32).wrapping_add(0x8));
                            c.swc1(0, (c.g[V1][0] as u32).wrapping_add(0x18));
                            c.swc1(3, (c.g[V1][0] as u32).wrapping_add(0x24));
                            c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x3020));
                            c.mfc1(4, 4);
                            c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0x3020));
                            c.qmtc2(4, 3);
                            c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                            c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x3030));
                            c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x3030));
                            c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x3010));
                            c.sw((c.g[SP][0] as u32).wrapping_add(0x301c), 0u64);
                            c.lqc2(8, (c.g[SP][0] as u32).wrapping_add(0x3010));
                            c.lqc2(4, (c.g[V1][0] as u32));
                            c.lqc2(5, (c.g[V1][0] as u32).wrapping_add(0x10));
                            c.lqc2(6, (c.g[V1][0] as u32).wrapping_add(0x20));
                            c.lqc2(7, (c.g[V1][0] as u32).wrapping_add(0x30));
                            c.vu0().mula(0b1111, 4, Src::Bc(8, X));
                            c.vu0().madda(0b1111, 5, Src::Bc(8, Y));
                            c.vu0().madda(0b1111, 6, Src::Bc(8, Z));
                            c.vu0().madd(0b1111, 12, 7, Src::Bc(8, W));
                            c.sqc2(12, (c.g[SP][0] as u32).wrapping_add(0x3030));
                            c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x3030));
                            c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x3010));
                            c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x3020));
                            c.swc1(5, (c.g[A3][0] as u32).wrapping_add(0xc));
                            c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x3010));
                            let t = c.g[A1][0] != 0u64;
                            c.sq(2, (c.g[V1][0] as u32).wrapping_add(0x30));
                            if t {
                                if event_due(c) {
                                    deliver_event_here(c, 0x0030e768);
                                }
                                continue 'l_30e768;
                            } else {
                                break 'b_30e81c;
                            }
                        }
                    }
                }
                c.cycles += 5;
                c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                c.g[S5][0] = 0u64;
                c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x18));
                c.g[A0][0] = 0u64;
                // Per bank: compile the shadow/vertex data through the vtable (+0x374).
                'l_30e830: loop {
                    'b_30e91c: {
                        c.cycles += 2;
                        let t = (c.g[A1][0] as i64) <= 0;
                        c.g[FP][0] = sx((c.g[S5][0] as u32).wrapping_add(0x1));
                        if t {
                            break 'b_30e91c;
                        } else {
                            c.cycles += 2;
                            c.g[S7][0] = 0x58;
                            'l_30e840: loop {
                                'b_30e908: {
                                    'b_30e904: {
                                        'b_30e8b8: {
                                            c.cycles += 2;
                                            let t = c.g[V1][0] == 0u64;
                                            c.g[S0][0] = 0u64;
                                            if t {
                                                break 'b_30e8b8;
                                            } else {
                                                c.cycles += 3;
                                                c.g[V0][0] =
                                                    c.lw((c.g[S1][0] as u32).wrapping_add(0x4));
                                                let t = (c.g[V0][0] as i64) <= 0;
                                                c.g[S4][0] =
                                                    sx((c.g[A0][0] as u32).wrapping_add(0x1));
                                                if t {
                                                    break 'b_30e904;
                                                } else {
                                                    c.cycles += 3;
                                                    c.mult(0, 19, 4, 23);
                                                    c.g[S2][0] = sx((c.g[S5][0] as u32) << 3);
                                                    c.g[V0][0] =
                                                        c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                                                    'l_30e860: loop {
                                                        'b_30e89c: {
                                                            c.cycles += 8;
                                                            c.g[A0][0] =
                                                                sx((c.g[S0][0] as u32) << 4);
                                                            c.g[V0][0] = sx((c.g[S3][0] as u32)
                                                                .wrapping_add((c.g[V0][0] as u32)));
                                                            c.g[V0][0] = sx((c.g[V0][0] as u32)
                                                                .wrapping_add((c.g[S2][0] as u32)));
                                                            c.g[V1][0] = c.lw((c.g[V0][0] as u32)
                                                                .wrapping_add(0x1c));
                                                            c.g[A2][0] = sx((c.g[A0][0] as u32)
                                                                .wrapping_add((c.g[V1][0] as u32)));
                                                            c.g[A1][0] = c.lw((c.g[A2][0] as u32));
                                                            let t = c.g[A1][0] == 0u64;
                                                            c.g[T0][0] = 0u64;
                                                            if t {
                                                                break 'b_30e89c;
                                                            } else {
                                                                c.cycles += 7;
                                                                c.g[V0][0] = c
                                                                    .lw((c.g[S6][0] as u32)
                                                                        .wrapping_add(0x10d8));
                                                                c.g[A3][0] = c
                                                                    .lw((c.g[A2][0] as u32)
                                                                        .wrapping_add(0xc));
                                                                c.g[A0][0] = c
                                                                    .lh((c.g[V0][0] as u32)
                                                                        .wrapping_add(0x370));
                                                                c.g[V1][0] = c
                                                                    .lw((c.g[V0][0] as u32)
                                                                        .wrapping_add(0x374));
                                                                c.g[A2][0] = c
                                                                    .lw((c.g[A2][0] as u32)
                                                                        .wrapping_add(0x8));
                                                                let t = c.g[V1][0] as u32;
                                                                c.g[A0][0] = sx((c.g[S6][0]
                                                                    as u32)
                                                                    .wrapping_add(
                                                                        (c.g[A0][0] as u32),
                                                                    ));
                                                                call_ptr(c, t, 0x0030e89c)?;
                                                                break 'b_30e89c;
                                                            }
                                                        }
                                                        c.cycles += 5;
                                                        c.g[V0][0] = c
                                                            .lw((c.g[S1][0] as u32)
                                                                .wrapping_add(0x4));
                                                        c.g[S0][0] =
                                                            sx((c.g[S0][0] as u32)
                                                                .wrapping_add(0x1));
                                                        c.g[V0][0] = ((c.g[S0][0] as i64)
                                                            < (c.g[V0][0] as i64))
                                                            as u64;
                                                        if c.g[V0][0] != 0u64 {
                                                            c.g[V0][0] = c.lw((c.g[S1][0] as u32)
                                                                .wrapping_add(0xc));
                                                            if event_due(c) {
                                                                deliver_event_here(c, 0x0030e860);
                                                            }
                                                            continue 'l_30e860;
                                                        } else {
                                                            c.cycles += 2;
                                                            let t = true;
                                                            c.g[V0][0] = c.lw((c.g[S1][0] as u32)
                                                                .wrapping_add(0x8));
                                                            if t {
                                                                break 'b_30e908;
                                                            } else {
                                                                break 'b_30e8b8;
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                        c.cycles += 9;
                                        c.mult(0, 2, 4, 23);
                                        c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                                        c.g[A2][0] = sx((c.g[S5][0] as u32) << 3);
                                        c.g[V0][0] =
                                            sx((c.g[V0][0] as u32)
                                                .wrapping_add((c.g[V1][0] as u32)));
                                        c.g[V0][0] =
                                            sx((c.g[V0][0] as u32)
                                                .wrapping_add((c.g[A2][0] as u32)));
                                        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x1c));
                                        c.g[A1][0] = c.lw((c.g[V1][0] as u32));
                                        let t = c.g[A1][0] == 0u64;
                                        c.g[S4][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                                        if t {
                                            break 'b_30e904;
                                        } else {
                                            c.cycles += 10;
                                            c.g[V1][0] =
                                                c.lw((c.g[S6][0] as u32).wrapping_add(0x10d8));
                                            c.g[V0][0] = sx((c.g[S1][0] as u32)
                                                .wrapping_add((c.g[A2][0] as u32)));
                                            c.g[T1][0] = c.g[V0][0];
                                            c.g[A3][0] =
                                                c.lw((c.g[V0][0] as u32).wrapping_add(0x44));
                                            c.g[A0][0] =
                                                c.lh((c.g[V1][0] as u32).wrapping_add(0x370));
                                            c.g[T0][0] = 0u64;
                                            c.g[V0][0] =
                                                c.lw((c.g[V1][0] as u32).wrapping_add(0x374));
                                            c.g[A2][0] =
                                                c.lw((c.g[T1][0] as u32).wrapping_add(0x40));
                                            let t = c.g[V0][0] as u32;
                                            c.g[A0][0] = sx((c.g[S6][0] as u32)
                                                .wrapping_add((c.g[A0][0] as u32)));
                                            call_ptr(c, t, 0x0030e904)?;
                                            break 'b_30e904;
                                        }
                                    }
                                    c.cycles += 1;
                                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                                    break 'b_30e908;
                                }
                                c.cycles += 5;
                                c.g[A0][0] = c.g[S4][0];
                                c.g[A1][0] = c.g[V0][0];
                                c.g[V0][0] = ((c.g[A0][0] as i64) < (c.g[V0][0] as i64)) as u64;
                                let t = c.g[V0][0] != 0u64;
                                c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x18));
                                if t {
                                    if event_due(c) {
                                        deliver_event_here(c, 0x0030e840);
                                    }
                                    continue 'l_30e840;
                                } else {
                                    break 'b_30e91c;
                                }
                            }
                        }
                    }
                    c.cycles += 4;
                    c.g[S5][0] = c.g[FP][0];
                    c.g[V0][0] = ((c.g[S5][0] as i64) < 4i64) as u64;
                    if c.g[V0][0] != 0u64 {
                        c.g[A0][0] = 0u64;
                        if event_due(c) {
                            deliver_event_here(c, 0x0030e830);
                        }
                        continue 'l_30e830;
                    } else {
                        'b_30e9b4: {
                            c.cycles += 2;
                            let t = c.g[V1][0] != 0u64;
                            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x31b0));
                            if t {
                                break 'b_30e9b4;
                            } else {
                                'b_30e9b0: {
                                    c.cycles += 14;
                                    c.g[V0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0xe80));
                                    c.g[A0][0] = 0xc;
                                    c.g[A1][0] = 0x490000;
                                    c.g[A2][0] = 0u64;
                                    c.mult(0, 0, 2, 4);
                                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x62c0));
                                    c.sw((c.g[S1][0] as u32).wrapping_add(0x12c), c.g[V0][0]);
                                    c.g[A0][0] = c.lo[0];
                                    c.g[A3][0] = 0u64;
                                    call_ptr(c, 0x00317e30, 0x0030e95c)?;
                                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x12c));
                                    c.g[A1][0] = 0u64;
                                    let t = (c.g[V1][0] as i64) <= 0;
                                    c.sw((c.g[S1][0] as u32).wrapping_add(0x130), c.g[V0][0]);
                                    if t {
                                        break 'b_30e9b0;
                                    } else {
                                        c.cycles += 3;
                                        c.g[A0][0] = sx((c.g[S6][0] as u32).wrapping_add(0x280));
                                        c.g[V1][0] = 0u64;
                                        'l_30e978: loop {
                                            c.cycles += 14;
                                            c.g[V0][0] =
                                                c.lw((c.g[S1][0] as u32).wrapping_add(0x130));
                                            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1));
                                            c.g[V0][0] = sx((c.g[V1][0] as u32)
                                                .wrapping_add((c.g[V0][0] as u32)));
                                            c.ldl(6, (c.g[A0][0] as u32).wrapping_add(0x7));
                                            c.ldr(6, (c.g[A0][0] as u32));
                                            c.g[A3][0] =
                                                c.lw((c.g[A0][0] as u32).wrapping_add(0x8));
                                            c.sdl(6, (c.g[V0][0] as u32).wrapping_add(0x7));
                                            c.sdr(6, (c.g[V0][0] as u32));
                                            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0xc));
                                            c.sw((c.g[V0][0] as u32).wrapping_add(0x8), c.g[A3][0]);
                                            c.g[V0][0] =
                                                c.lw((c.g[S1][0] as u32).wrapping_add(0x12c));
                                            c.g[V0][0] =
                                                ((c.g[A1][0] as i64) < (c.g[V0][0] as i64)) as u64;
                                            let t = c.g[V0][0] != 0u64;
                                            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0xc));
                                            if t {
                                                if event_due(c) {
                                                    deliver_event_here(c, 0x0030e978);
                                                }
                                                continue 'l_30e978;
                                            } else {
                                                break 'b_30e9b0;
                                            }
                                        }
                                    }
                                }
                                c.cycles += 1;
                                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x31b0));
                                break 'b_30e9b4;
                            }
                        }
                        c.cycles += 11;
                        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x31a0));
                        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x3190));
                        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x3180));
                        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x3170));
                        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x3160));
                        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x3150));
                        c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x3140));
                        c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x3130));
                        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x3120));
                        let t = c.g[RA][0] as u32;
                        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x31c0));
                        c.pc = t;
                        return Ok(());
                    }
                }
            }
        }
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// RiderModel_GetBoneMask (0x310ce8)

// ---------------------------------------------------------------------------
// AnimDataBase_AllocChanCache (0x310f18)

/// `void BELibrary::LoadCharDB()` (0x149bb8, `cBELibrary::loadData`): reset
/// the back-end library: the reward DB, the race DB (6 ids), the six rider
/// slots, load `data/be/charDB.dbl` into the character table, build the ten
/// rows of the equipment value table (+5 of the base table), initialise the
/// three profile libraries and fill the grab-point score table with its
/// constants.
/// NOT installed (no `OVERRIDES` entry, no test): its real callees
/// (`RewardsFile_Load`, `EAFile_LoadFileEx`) go through the file queue and
/// `BoltFile_Acquire`, which have no override slot to fake, so a differential
/// fixture cannot be bounded.
pub fn belibrary_load_char_db(c: &mut Cpu) {
    guest(c, |c| {
        ssx3_ee_rt::prof::enter(c, 0x00149bb8);
        c.cycles += 22;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x50));
        c.g[A0][0] = 0x4a0000;
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x6750));
        c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.sd(c.g[SP][0] as u32, c.g[RA][0]);
        c.g[S3][0] = 0x530000;
        Callee {
            addr: 0x0014c6a0,
            f: ee::s01::Bolts_LoadDB,
        }
        .call(c, 0x00149be0)?;
        c.g[A0][0] = 0x4c0000;
        c.g[A1][0] = 0u64;
        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x3e98));
        Callee {
            addr: 0x0015ad58,
            f: ee::s01::RewardsFile_Load,
        }
        .call(c, 0x00149bf0)?;
        c.g[S0][0] = 0x530000;
        c.g[A1][0] = 0u64;
        c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x5b0));
        c.g[A2][0] = 0x4c;
        c.g[A0][0] = c.g[S0][0];
        call_ptr(c, 0x00416210, 0x00149c08)?;
        c.g[T4][0] = 0u64;
        'l_149c10: loop {
            c.cycles += 7;
            c.sw(c.g[S0][0] as u32, c.g[T4][0]);
            c.sw((c.g[S0][0] as u32).wrapping_add(0x18), c.g[T4][0]);
            c.g[T4][0] = sx((c.g[T4][0] as u32).wrapping_add(0x1));
            c.g[V0][0] = ((c.g[T4][0] as i64) < 6i64) as u64;
            let t = c.g[V0][0] != 0u64;
            c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x4));
            if t {
                if event_due(c) {
                    deliver_event_here(c, 0x00149c10);
                }
                continue 'l_149c10;
            } else {
                c.cycles += 9;
                c.g[S0][0] = 0x530000;
                c.g[A1][0] = 0u64;
                c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x5b20));
                c.g[A2][0] = 0xa8;
                c.g[A0][0] = c.g[S0][0];
                call_ptr(c, 0x00416210, 0x00149c44)?;
                c.g[A0][0] = 0x4;
                c.g[V1][0] = sx((c.g[S0][0] as u32).wrapping_add(0xa8));
                c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                'l_149c50: loop {
                    c.cycles += 8;
                    c.sb(c.g[S0][0] as u32, 0u64);
                    c.g[V0][0] = c.g[V0][0] | 0x2;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x10), c.g[V0][0]);
                    c.sb((c.g[S0][0] as u32).wrapping_add(0x11), c.g[A0][0]);
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1c));
                    c.g[V0][0] = ((c.g[S0][0] as i64) < (c.g[V1][0] as i64)) as u64;
                    if c.g[V0][0] != 0u64 {
                        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                        if event_due(c) {
                            deliver_event_here(c, 0x00149c50);
                        }
                        continue 'l_149c50;
                    } else {
                        'b_149cac: {
                            c.cycles += 12;
                            c.g[A0][0] = 0x460000;
                            c.g[A1][0] = 0x100;
                            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x5d20));
                            call_ptr(c, 0x003e18c8, 0x00149c80)?;
                            c.g[S0][0] = c.g[V0][0];
                            c.g[A0][0] = 0x530000;
                            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x970));
                            c.g[A1][0] = c.g[S0][0];
                            c.g[A2][0] = 0x550;
                            call_ptr(c, 0x0041605c, 0x00149c98)?;
                            let t = c.g[S0][0] == 0u64;
                            c.g[V0][0] = 0x530000;
                            if t {
                                break 'b_149cac;
                            } else {
                                c.cycles += 3;
                                c.g[A0][0] = c.g[S0][0];
                                call_ptr(c, 0x00317e98, 0x00149ca8)?;
                                c.g[V0][0] = 0x530000;
                                break 'b_149cac;
                            }
                        }
                        c.cycles += 7;
                        c.g[V1][0] = 0x440000;
                        c.g[T1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x8d8));
                        c.g[T2][0] = sx((c.g[V1][0] as u32).wrapping_add(0xf00));
                        c.g[T4][0] = 0u64;
                        c.g[T5][0] = 0xb;
                        c.g[T3][0] = sx((c.g[T1][0] as u32).wrapping_add(0xd));
                        'l_149cc8: loop {
                            c.cycles += 35;
                            c.g[A0][0] = c.lbu(c.g[T2][0] as u32);
                            c.g[A2][0] = c.lbu((c.g[T2][0] as u32).wrapping_add(0x1));
                            c.g[A3][0] = c.lbu((c.g[T2][0] as u32).wrapping_add(0x2));
                            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x5));
                            c.g[T0][0] = c.lbu((c.g[T2][0] as u32).wrapping_add(0x3));
                            c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x5));
                            c.g[A1][0] = c.lbu((c.g[T2][0] as u32).wrapping_add(0x4));
                            c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x5));
                            c.g[V1][0] = c.lbu((c.g[T2][0] as u32).wrapping_add(0x5));
                            c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_add(0x5));
                            c.g[V0][0] = c.lbu((c.g[T2][0] as u32).wrapping_add(0x6));
                            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x5));
                            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x5));
                            c.sb(c.g[T1][0] as u32, c.g[T4][0]);
                            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x5));
                            c.sb((c.g[T1][0] as u32).wrapping_add(0x1), c.g[A0][0]);
                            c.sb((c.g[T1][0] as u32).wrapping_add(0x7), c.g[V0][0]);
                            c.g[T4][0] = sx((c.g[T4][0] as u32).wrapping_add(0x1));
                            c.sb((c.g[T1][0] as u32).wrapping_add(0x2), c.g[A2][0]);
                            c.g[T2][0] = sx((c.g[T2][0] as u32).wrapping_add(0x7));
                            c.sb((c.g[T1][0] as u32).wrapping_add(0x3), c.g[A3][0]);
                            c.g[V0][0] = ((c.g[T4][0] as i64) < 10i64) as u64;
                            c.sb((c.g[T1][0] as u32).wrapping_add(0x4), c.g[T0][0]);
                            c.sb((c.g[T1][0] as u32).wrapping_add(0x5), c.g[A1][0]);
                            c.sb((c.g[T1][0] as u32).wrapping_add(0x6), c.g[V1][0]);
                            c.sb((c.g[T3][0] as u32).wrapping_sub(0x4), c.g[T5][0]);
                            c.sb((c.g[T3][0] as u32).wrapping_sub(0x2), c.g[T5][0]);
                            c.sb((c.g[T3][0] as u32).wrapping_sub(0x5), c.g[T5][0]);
                            c.sb((c.g[T3][0] as u32).wrapping_sub(0x1), c.g[T5][0]);
                            c.sb((c.g[T3][0] as u32).wrapping_add(0x1), c.g[T5][0]);
                            c.sb(c.g[T3][0] as u32, c.g[T5][0]);
                            c.sb((c.g[T1][0] as u32).wrapping_add(0xa), c.g[T5][0]);
                            c.g[T3][0] = sx((c.g[T3][0] as u32).wrapping_add(0xf));
                            let t = c.g[V0][0] != 0u64;
                            c.g[T1][0] = sx((c.g[T1][0] as u32).wrapping_add(0xf));
                            if t {
                                if event_due(c) {
                                    deliver_event_here(c, 0x00149cc8);
                                }
                                continue 'l_149cc8;
                            } else {
                                c.cycles += 13;
                                c.g[A0][0] = 0x530000;
                                c.g[A1][0] = 0u64;
                                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x5898));
                                c.g[A2][0] = 0x288;
                                call_ptr(c, 0x00416210, 0x00149d68)?;
                                c.g[S2][0] = 0x9b50;
                                c.g[V1][0] = 0x4a0000;
                                c.g[V0][0] = 0x10000;
                                c.g[S0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x6ca8));
                                c.g[V0][0] = c.g[V0][0] | 0xd1f0;
                                c.g[S1][0] =
                                    sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                c.g[A0][0] = c.g[S0][0];
                                'l_149d88: loop {
                                    c.cycles += 6;
                                    c.g[A1][0] = 0x1;
                                    Callee {
                                        addr: 0x001567b8,
                                        f: ee::s01::BE_ResetProfileCharacters,
                                    }
                                    .call(c, 0x00149d90)?;
                                    c.g[S0][0] =
                                        sx((c.g[S0][0] as u32).wrapping_add(c.g[S2][0] as u32));
                                    c.g[V0][0] = ((c.g[S0][0] as i64) < (c.g[S1][0] as i64)) as u64;
                                    let t = c.g[V0][0] != 0u64;
                                    c.g[A0][0] = c.g[S0][0];
                                    if t {
                                        if event_due(c) {
                                            deliver_event_here(c, 0x00149d88);
                                        }
                                        continue 'l_149d88;
                                    } else {
                                        c.cycles += 182;
                                        c.g[V0][0] = sx((c.g[S3][0] as u32).wrapping_add(0x600));
                                        c.sw((c.g[S3][0] as u32).wrapping_add(0x600), 0u64);
                                        c.g[A1][0] = 0xc8;
                                        c.g[V1][0] = 0x190;
                                        c.g[A3][0] = 0x12c;
                                        c.g[T1][0] = 0xfa;
                                        c.g[T0][0] = 0x15e;
                                        c.g[A2][0] = 0x1f4;
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x70), c.g[T0][0]);
                                        c.g[A0][0] = 0xbb8;
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x48), c.g[T1][0]);
                                        c.g[T2][0] = 0x3e8;
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x88), c.g[A3][0]);
                                        c.g[T0][0] = 0x7d0;
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x8c), c.g[V1][0]);
                                        c.g[T3][0] = 0x9c4;
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x4), 0u64);
                                        c.g[T4][0] = 0xfa0;
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x18), c.g[A1][0]);
                                        c.g[T5][0] = 0x1388;
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x1c), c.g[V1][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x20), c.g[A1][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x24), c.g[V1][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x28), c.g[A1][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x2c), c.g[V1][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x30), c.g[A1][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x34), c.g[V1][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x38), c.g[T1][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x3c), c.g[V1][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x40), c.g[T1][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x44), c.g[V1][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x4c), c.g[V1][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x50), c.g[A3][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x54), c.g[V1][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x58), c.g[A3][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x5c), c.g[V1][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x60), c.g[A3][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x64), c.g[V1][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x68), c.g[A3][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x6c), c.g[V1][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x74), c.g[V1][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x78), c.g[A3][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x7c), c.g[V1][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x80), c.g[A3][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x84), c.g[V1][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x98), c.g[A1][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x9c), c.g[A2][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x108), c.g[A1][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x10c), c.g[A2][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0xa0), c.g[A1][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0xa4), c.g[A2][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0xa8), c.g[A1][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0xac), c.g[A2][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0xb0), c.g[A1][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0xb4), c.g[A2][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0xb8), c.g[A1][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0xbc), c.g[A2][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0xc0), c.g[A1][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0xc4), c.g[A2][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0xc8), c.g[A1][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0xcc), c.g[A2][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0xd0), c.g[A1][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0xd4), c.g[A2][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0xd8), c.g[A1][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0xdc), c.g[A2][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0xe0), c.g[A1][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0xe4), c.g[A2][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0xe8), c.g[A1][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0xec), c.g[A2][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0xf0), c.g[A1][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0xf4), c.g[A2][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0xf8), c.g[A1][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0xfc), c.g[A2][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x100), c.g[A1][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x104), c.g[A2][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x148), c.g[T2][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x14c), c.g[A0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x158), c.g[T0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x15c), c.g[A0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x168), c.g[T3][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x16c), c.g[A0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x150), c.g[T2][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x154), c.g[A0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x160), c.g[T0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x164), c.g[A0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x170), c.g[T3][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x174), c.g[A0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x178), c.g[T2][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x17c), c.g[A0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x188), c.g[T0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x18c), c.g[A0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x198), c.g[T3][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x19c), c.g[A0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x180), c.g[T2][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x184), c.g[A0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x190), c.g[T0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x194), c.g[A0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x1a0), c.g[T3][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x1a4), c.g[A0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x1a8), c.g[T2][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x1ac), c.g[A0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x1b8), c.g[T0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x1bc), c.g[A0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x1c8), c.g[T3][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x1cc), c.g[A0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x1b0), c.g[T2][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x1b4), c.g[A0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x1c0), c.g[T0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x1c4), c.g[A0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x1d0), c.g[T3][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x1d4), c.g[A0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x118), c.g[T2][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x11c), c.g[A0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x128), c.g[T0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x12c), c.g[A0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x1e0), c.g[T2][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x1f0), c.g[T0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x200), c.g[T3][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x138), c.g[T3][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x13c), c.g[A0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x120), c.g[T2][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x124), c.g[A0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x130), c.g[T0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x134), c.g[A0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x140), c.g[T3][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x144), c.g[A0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x208), c.g[T2][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x20c), c.g[A0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x218), c.g[T0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x21c), c.g[A0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x228), c.g[T3][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x22c), c.g[A0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x210), c.g[T2][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x214), c.g[A0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x220), c.g[T0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x224), c.g[A0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x230), c.g[T3][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x234), c.g[A0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x1d8), c.g[T2][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x1dc), c.g[A0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x1e8), c.g[T0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x1ec), c.g[A0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x1f8), c.g[T3][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x1fc), c.g[A0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x1e4), c.g[A0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x1f4), c.g[A0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x204), c.g[A0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x238), c.g[A0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x23c), c.g[T4][0]);
                                        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x40));
                                        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x30));
                                        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x20));
                                        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x10));
                                        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x2a4), c.g[T5][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x280), c.g[A0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x284), c.g[T4][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x240), c.g[A0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x244), c.g[T4][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x248), c.g[A0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x24c), c.g[T4][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x250), c.g[A0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x254), c.g[T4][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x258), c.g[A0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x25c), c.g[T4][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x260), c.g[A0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x264), c.g[T4][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x268), c.g[A0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x26c), c.g[T4][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x270), c.g[A0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x274), c.g[T4][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x278), c.g[A0][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x27c), c.g[T4][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x288), c.g[T5][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x28c), c.g[T5][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x290), c.g[T5][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x294), c.g[T5][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x298), c.g[T5][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x29c), c.g[T5][0]);
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x2a0), c.g[T5][0]);
                                        let t = c.g[RA][0] as u32;
                                        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
                                        c.pc = t;
                                        return Ok(());
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::fakes::machine;

    use crate::difftest::fakes::FAKE;

    use crate::difftest::put_vec;
    use crate::difftest::scramble;
    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    pub(crate) use crate::game::ai::rider::tests::MODEL_2 as MODEL;

    use ssx3_ee as ee;

    // -------------------------------- ADF data source / animation combo

    // ------------------------------------------------------------ AnimDataBase

    // -----------------------------------------------------------------------
    // RiderModel_LoadState.

    pub(crate) const SEEDS_4: u32 = 60;

    // Fixture objects, all inside RAM below the test stack.
    pub(crate) const MODEL_2: u32 = DATA;
    // the rider model
    pub(crate) const STATES: u32 = DATA + 0x2000;
    // `sAnimState` per bone, 0x50 apart
    pub(crate) const BONES: u32 = DATA + 0x4000;
    // the model's bone list, 0x50 apart
    pub(crate) const CHANS: u32 = DATA + 0x5000;
    // global animation-channel table
    pub(crate) const WORDS: u32 = DATA + 0x6000;
    // model+0x1c
    pub(crate) const FLOATS: u32 = DATA + 0x6400;
    // model+0x20
    pub(crate) const VEC_A: u32 = DATA + 0x6800;
    // model+0x24
    pub(crate) const VEC_B: u32 = DATA + 0x6c00;
    // model+0x28
    pub(crate) const MATS: u32 = DATA + 0x7000;
    // model+0x3c
    pub(crate) const AUX: u32 = DATA + 0x7800;
    // *(bone+0x38)
    pub(crate) const IDX: u32 = DATA + 0x7c00;
    // *(bone+0x40)

    #[test]
    fn rider_model_blend_anim_pose_matches() {
        check(
            ssx3_ee::s10::f_0030f2b0__generated,
            rider_model_blend_anim_pose,
            250,
            &|c, seed| {
                let mut r = Rng(0x30f2_b0a5_1c3d ^ seed as u64);
                scramble(c, &mut r);

                c.g[GP][0] = GAME_GP as u64;
                // No animation channels are registered for this frame, so the
                // sampler's channel lookups take their short paths.
                c.bus.write32(GAME_GP + 0xd08, CHANS);
                for i in 0..16 {
                    c.bus.write32(CHANS + 4 * i, 0);
                }

                let bones = 1 + seed % 2;
                c.g[A0][0] = MODEL_2 as u64;
                c.g[A1][0] = bones as u64;
                c.g[A2][0] = STATES as u64;
                c.g[A3][0] = (seed % 2) as u64;

                // The model: bone list, per-bone arrays and the two blend masks.
                c.bus.write32(MODEL_2 + 0x8, bones);
                c.bus.write32(MODEL_2 + 0xc, BONES);
                c.bus.write32(MODEL_2 + 0x10, r.next_u32() % 32);
                c.bus.write32(MODEL_2 + 0x14, r.next_u32() % 4);
                c.bus.write32(MODEL_2 + 0x1c, WORDS);
                c.bus.write32(MODEL_2 + 0x20, FLOATS);
                c.bus.write32(MODEL_2 + 0x24, VEC_A);
                c.bus.write32(MODEL_2 + 0x28, VEC_B);
                c.bus.write32(MODEL_2 + 0x3c, MATS);
                let bits = if seed % 2 == 0 { 0u64 } else { u64::MAX };
                c.bus.write64(MODEL_2 + 0x150, bits);
                c.bus
                    .write64(MODEL_2 + 0x158, if seed % 3 == 0 { 0 } else { bits });
                for i in 0..16 {
                    c.bus.write32(WORDS + 4 * i, r.next_u32() % 8);
                    c.bus.write32(FLOATS + 4 * i, r.edge_f32());
                    put_vec(
                        c,
                        VEC_A + 16 * i,
                        [r.edge_f32(), r.edge_f32(), r.edge_f32(), 0x3f80_0000],
                    );
                    put_vec(
                        c,
                        VEC_B + 16 * i,
                        [r.edge_f32(), r.edge_f32(), r.edge_f32(), 0x3f80_0000],
                    );
                    put_vec(
                        c,
                        MATS + 16 * i,
                        [r.edge_f32(), r.edge_f32(), r.edge_f32(), 0x3f80_0000],
                    );
                }

                for b in 0..bones {
                    let bone = BONES + 0x50 * b;
                    c.bus.write32(bone + 0x4, r.next_u32() % 3);
                    c.bus.write32(bone + 0x8, r.next_u32() % 32);
                    c.bus.write32(bone + 0xc, r.next_u32() % 8);
                    c.bus.write32(bone + 0x10, r.next_u32() % 4);
                    c.bus.write32(bone + 0x38, AUX + 0x100 * b);
                    c.bus.write32(bone + 0x40, IDX + 0x40 * b);
                    // No channel samples for this bone: the sample path reaches
                    // `AnimDataBase_SampleChannel`, which needs a populated
                    // animation-cache/heap fixture (known runaway PC 0x31ef40).
                    c.bus.write32(bone + 0x44, 0);
                    c.bus.write32(bone + 0x4c, r.next_u32() % 3);
                    for k in 0..4 {
                        c.bus.write32(AUX + 0x100 * b + 4 * k, r.next_u32() % 4);
                        c.bus.write32(IDX + 0x40 * b + 4 * k, r.next_u32() % 8);
                    }

                    // The animation state this bone blends from.
                    let st = STATES + 0x50 * b;
                    for k in 0..20 {
                        c.bus.write32(st + 4 * k, r.next_u32() % 8);
                    }
                    // channel index (low byte) and byte offset (high 24 bits)
                    c.bus
                        .write32(st, (r.next_u32() & 0xff) | ((r.next_u32() % 0x40) << 8));
                    c.bus.write32(st + 0x8, b);
                    c.bus.write64(
                        st + 0x10,
                        if seed % 2 == 0 {
                            0
                        } else {
                            1u64 << (r.next_u32() % 64)
                        },
                    );
                    c.bus.write16(st + 0x14, (r.next_u32() % 4) as u16);
                    c.bus.write16(st + 0x16, (r.next_u32() % 4) as u16);
                    for k in 0x18..0x1c {
                        c.bus.write8(st + k, (r.next_u32() % 6) as u8);
                    }
                    for k in 0..4 {
                        c.bus.write32(st + 0x40 + 4 * k, r.edge_f32());
                    }
                }
            },
        );
    }

    // ----------------------------------------------------------- rider model

    use ssx3_ee_rt::cpu::sx;
    use ssx3_ee_rt::Cpu;

    use crate::difftest::fakes;

    use crate::difftest::fakes::covered;
    use crate::difftest::fakes::fake_call;
    use crate::difftest::fakes::mix;
    use crate::game::worldpainter::quadtree::tests::heap_init;
    use crate::game::worldpainter::quadtree::tests::pool_allocator;
    use crate::game::worldpainter::quadtree::tests::run;
    use crate::game::worldpainter::quadtree::tests::MEM_HEAP;

    // ------------------------------------------------- RiderModel_FindBone

    // ------------------------------------------------ RiderModel_LoadVariant

    pub(crate) const BASE: u32 = DATA + 0x20_0000;

    pub(crate) const MODEL_3: u32 = BASE;

    pub(crate) const PARTS: u32 = BASE + 0x1000;

    pub(crate) const NODES: u32 = BASE + 0x2000;

    pub(crate) const LOD_TABLES: u32 = BASE + 0x4000;

    pub(crate) const MESH_DATA: u32 = BASE + 0x6000;

    pub(crate) const GRAPHICS_MAN: u32 = BASE + 0x8000;

    pub(crate) const MAN_VTABLE: u32 = BASE + 0x9000;

    pub(crate) const BANKS: u32 = BASE + 0xa000;

    /// The mesh compiler behind the graphics manager's vtable slot `+0x36c`
    /// reports how many triangles it wrote through its `t0` argument.
    pub(crate) fn compile_miss(c: &mut Cpu, target: u32) {
        if target == FAKE {
            let n = (mix(c.g[A1][0] ^ c.cycles) % 4) as u32;
            let out = c.g[T0][0] as u32;
            c.bus.write32(out, n);
        }
        fake_call(c, target)
    }

    /// `RiderModel_Setup`: 1 to 4 parts (in or out of index order, so the real
    /// `qsort` has work), each with 0 to 3 nodes, 0 to 2 meshes and per-LOD mesh
    /// tables; the part array at its capacity or larger (the shrink path with a
    /// real heap block); the argument zero or not (compile the first mesh only,
    /// or every mesh of every channel); 0 to 2 shape banks. The graphics
    /// manager's compile calls are fakes that return triangle counts and
    /// sometimes unwind. The texture-name lookup loop (non-zero argument with
    /// banks that have entries) is not reached: banks have no entries.
    #[test]
    fn rider_model_setup_matches() {
        covered(
            ssx3_ee::s10::f_0030dbd0__generated,
            rider_model_setup,
            200,
            &|c, seed| {
                let mut r = machine(c, seed, 0x30_dbd0, 6);
                pool_allocator(c);
                heap_init(c);
                c.hooks.miss = compile_miss;
                // Constant matrices the setup copies (0x4ff1a0.. and 0x4ff230..).
                for i in 0..4u32 {
                    let mut v = [0u32; 4];
                    v[i as usize] = 0x3f80_0000;
                    put_vec(c, 0x004f_f1a0 + 0x10 * i, v);
                }
                for i in 0..2u32 {
                    put_vec(
                        c,
                        0x004f_f230 + 0x10 * i,
                        [r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()],
                    );
                }
                for a in (MODEL_3..MODEL + 0x200).step_by(4) {
                    c.bus.write32(a, 0);
                }
                for a in (BASE + 0x1000..BASE + 0xb000).step_by(4) {
                    c.bus.write32(a, 0);
                }
                let count = 1 + seed % 4;
                let arg = (seed >> 2) & 1;
                let cap = if (seed >> 3) & 1 == 0 {
                    count + 1 + (r.next_u32() & 1)
                } else {
                    count
                };
                let reversed = (seed >> 4) & 1 == 1;
                let lods = 1 + (r.next_u32() & 1);
                let parts = if cap > count {
                    run(
                        c,
                        0x0032_0058,
                        ssx3_ee::s10::f_00320058,
                        &[MEM_HEAP as u64, 16, (0x58 * cap) as u64],
                    ) as u32
                } else {
                    PARTS
                };
                let mut nodes = [0u32; 4];
                for n in nodes.iter_mut().take(count as usize) {
                    *n = r.next_u32() % 4;
                }
                if nodes.iter().sum::<u32>() == 0 {
                    nodes[0] = 1;
                }
                let total: u32 = nodes.iter().sum();
                for i in 0..count {
                    let e = parts + 0x58 * i;
                    for k in (0..0x58).step_by(4) {
                        c.bus.write32(e + k, 0);
                    }
                    let index = (if reversed { count - 1 - i } else { i }) * 2;
                    c.bus.write32(e, index);
                    c.bus.write32(e + 0x44, nodes[i as usize]);
                    c.bus.write32(e + 0x4c, r.next_u32() % 3);
                    let node_base = NODES + 0x200 * i;
                    c.bus.write32(e + 0x38, node_base);
                    for j in 0..nodes[i as usize] {
                        let n = node_base + 0x50 * j;
                        for k in (0..0x50).step_by(4) {
                            let v = r.f32(2.0);
                            c.bus.write32(n + k, v);
                        }
                        let parent = (r.next_u32() % (total + 1)) as i32 - 1;
                        c.bus.write16(n + 0x12, parent as u16);
                        c.bus.write16(n + 0x14, (r.next_u32() & 3) as u16);
                    }
                    for ch in 0..4u32 {
                        let table = LOD_TABLES + (i * 4 + ch) * 0x40;
                        c.bus.write32(e + 0x1c + 8 * ch, table);
                        for j in 0..lods {
                            let data = if r.next_u32() % 3 == 0 { 0 } else { MESH_DATA };
                            c.bus.write32(table + 0x10 * j, data);
                            c.bus.write32(table + 0x10 * j + 4, r.next_u32() & 0xff);
                        }
                    }
                }
                c.bus.write32(MODEL_3, cap);
                c.bus.write32(MODEL_3 + 4, lods);
                c.bus.write32(MODEL_3 + 8, count);
                c.bus.write32(MODEL_3 + 0xc, parts);
                let banks = r.next_u32() % 3;
                c.bus.write32(MODEL_3 + 0x60, banks);
                for k in 0..banks {
                    c.bus.write32(MODEL_3 + 0x64 + 4 * k, BANKS + 0x100 * k);
                }
                // The graphics manager: vtable object, name cache, no history buffer.
                c.bus.write32(GAME_GP + 0x2a90, GRAPHICS_MAN);
                c.bus.write32(GRAPHICS_MAN + 0x10d8, MAN_VTABLE);
                c.bus.write32(GRAPHICS_MAN + 0xe80, r.next_u32() % 4);
                for k in (0x280..0x2b0).step_by(4) {
                    c.bus.write32(GRAPHICS_MAN + k, r.next_u32());
                }
                for off in [0x368u32, 0x370] {
                    let delta = (r.next_u32() as i16 as i32 & !3) as u32;
                    c.bus.write16(MAN_VTABLE + off, delta as u16);
                }
                c.bus.write32(MAN_VTABLE + 0x36c, FAKE);
                c.bus.write32(MAN_VTABLE + 0x374, FAKE + 0x10);
                c.g[A0][0] = sx(MODEL_3);
                c.g[A1][0] = arg as u64;
                c.pc = 0x0030_dbd0;
            },
        );
    }

    // ----------------------------------------------------------------------
    // RiderModel_GetBoneMask

    // ----------------------------------------------------------------------
    // AnimDataBase_AllocChanCache

    pub(crate) use crate::game::scripter::ssxscriptengine::tests::OC427_CTRL;
    pub(crate) use crate::game::scripter::ssxscriptengine::tests::OC427_MAGIC;
    use std::ptr::addr_of_mut;

    pub(crate) use crate::game::scripter::ssxscriptengine::tests::oc427_queue_base;

    /// Pop the next queued value of callee `addr`.
    pub(crate) fn oc427_pop(c: &mut Cpu, addr: u32) -> Option<u64> {
        let q = oc427_queue_base(addr);
        let head = c.bus.read32(q);
        if head < c.bus.read32(q + 4) {
            c.bus.write32(q, head + 1);
            Some(c.bus.read64(q + 8 + 8 * head))
        } else {
            None
        }
    }

    /// A gated callee fake: logs the call like `fakes::fake`, then returns the
    /// next queued value; `NextToken` stores it as the parser's token
    /// instead, `GetView` fills the pose it was asked for.
    pub(crate) fn oc427_fake_call(c: &mut Cpu, addr: u32, ra: u32) {
        let a0 = c.g[A0][0] as u32;
        let n = c.bus.read32(fakes::LOG_COUNT);
        fakes::fake(c, addr, ra);
        if c.pc != ra {
            return;
        }
        match addr {
            0x0032_1af0 => {
                if let Some(token) = oc427_pop(c, addr) {
                    c.bus.write32(a0 + 0x98, token as u32);
                }
            }
            0x0016_73a0 => {
                for k in 0..8u32 {
                    c.bus
                        .write32(a0 + 4 * k, fakes::mix(n as u64 * 8 + k as u64) as u32);
                }
            }
            _ => {
                if let Some(v) = oc427_pop(c, addr) {
                    c.g[V0][0] = v;
                }
            }
        }
    }

    macro_rules! oc427_fakes {
        ($(($name:ident, $addr:expr, $shard:ident, $slot:ident, $gen:ident)),* $(,)?) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(OC427_CTRL) != OC427_MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($name), ee::$shard::$gen);
                    }
                    let ra = c.g[RA][0] as u32;
                    oc427_fake_call(c, $addr, ra);
                }
            )*

            /// Hooks the gated fakes into the callees' override slots (once per
            /// process; with the gate off they run what the slots held).
            pub(crate) fn oc427_install_fakes() {
                $( fakes::hook(addr_of_mut!(ee::$shard::$slot), $name, fakes::prev_cell($name)); )*
            }
        };
    }

    oc427_fakes! {
        (oc427_fake_00283d28, 0x0028_3d28, s07, OVERRIDE_00283D28, f_00283d28__generated),
        (oc427_fake_00283d70, 0x0028_3d70, s07, OVERRIDE_00283D70, f_00283d70__generated),
        (oc427_fake_00277dd8, 0x0027_7dd8, s07, OVERRIDE_00277DD8, f_00277dd8__generated),
        (oc427_fake_002795d0, 0x0027_95d0, s07, OVERRIDE_002795D0, f_002795d0__generated),
        (oc427_fake_00279528, 0x0027_9528, s07, OVERRIDE_00279528, f_00279528__generated),
        (oc427_fake_002838e8, 0x0028_38e8, s07, OVERRIDE_002838E8, f_002838e8__generated),
        (oc427_fake_00273dc0, 0x0027_3dc0, s07, OVERRIDE_00273DC0, f_00273dc0__generated),
        (oc427_fake_00274d70, 0x0027_4d70, s07, OVERRIDE_00274D70, f_00274d70__generated),
        (oc427_fake_00274c20, 0x0027_4c20, s07, OVERRIDE_00274C20, f_00274c20__generated),
        (oc427_fake_002743c8, 0x0027_43c8, s07, OVERRIDE_002743C8, f_002743c8__generated),
        (oc427_fake_00273a60, 0x0027_3a60, s07, OVERRIDE_00273A60, f_00273a60__generated),
        (oc427_fake_00281c40, 0x0028_1c40, s07, OVERRIDE_00281C40, f_00281c40__generated),
        (oc427_fake_0027d2e8, 0x0027_d2e8, s07, OVERRIDE_0027D2E8, f_0027d2e8__generated),
        (oc427_fake_0027d2f0, 0x0027_d2f0, s07, OVERRIDE_0027D2F0, f_0027d2f0__generated),
        (oc427_fake_00116fa8, 0x0011_6fa8, s00, OVERRIDE_00116FA8, f_00116fa8__generated),
        (oc427_fake_0014dc80, 0x0014_dc80, s01, OVERRIDE_0014DC80, f_0014dc80__generated),
        (oc427_fake_0014dd58, 0x0014_dd58, s01, OVERRIDE_0014DD58, f_0014dd58__generated),
        (oc427_fake_00144bc0, 0x0014_4bc0, s01, OVERRIDE_00144BC0, f_00144bc0__generated),
        (oc427_fake_0014c6a0, 0x0014_c6a0, s01, OVERRIDE_0014C6A0, f_0014c6a0__generated),
        (oc427_fake_001567b8, 0x0015_67b8, s01, OVERRIDE_001567B8, f_001567b8__generated),
        (oc427_fake_001538e8, 0x0015_38e8, s01, OVERRIDE_001538E8, f_001538e8__generated),
        (oc427_fake_00146e98, 0x0014_6e98, s01, OVERRIDE_00146E98, f_00146e98__generated),
        (oc427_fake_00147398, 0x0014_7398, s01, OVERRIDE_00147398, f_00147398__generated),
        (oc427_fake_00145750, 0x0014_5750, s01, OVERRIDE_00145750, f_00145750__generated),
        (oc427_fake_0014a130, 0x0014_a130, s01, OVERRIDE_0014A130, f_0014a130__generated),
        (oc427_fake_001535c0, 0x0015_35c0, s01, OVERRIDE_001535C0, f_001535c0__generated),
        (oc427_fake_00176d68, 0x0017_6d68, s02, OVERRIDE_00176D68, f_00176d68__generated),
        (oc427_fake_00166640, 0x0016_6640, s02, OVERRIDE_00166640, f_00166640__generated),
        (oc427_fake_00166f90, 0x0016_6f90, s02, OVERRIDE_00166F90, f_00166f90__generated),
        (oc427_fake_001673a0, 0x0016_73a0, s02, OVERRIDE_001673A0, f_001673a0__generated),
        (oc427_fake_00317e30, 0x0031_7e30, s10, OVERRIDE_00317E30, f_00317e30__generated),
        (oc427_fake_0031c228, 0x0031_c228, s10, OVERRIDE_0031C228, f_0031c228__generated),
        (oc427_fake_0031c128, 0x0031_c128, s10, OVERRIDE_0031C128, f_0031c128__generated),
        (oc427_fake_00317e98, 0x0031_7e98, s10, OVERRIDE_00317E98, f_00317e98__generated),
        (oc427_fake_003177f0, 0x0031_77f0, s10, OVERRIDE_003177F0, f_003177f0__generated),
        (oc427_fake_00317d70, 0x0031_7d70, s10, OVERRIDE_00317D70, f_00317d70__generated),
        (oc427_fake_00321500, 0x0032_1500, s10, OVERRIDE_00321500, f_00321500__generated),
        (oc427_fake_00321af0, 0x0032_1af0, s10, OVERRIDE_00321AF0, f_00321af0__generated),
        (oc427_fake_00323268, 0x0032_3268, s10, OVERRIDE_00323268, f_00323268__generated),
        (oc427_fake_0031bf60, 0x0031_bf60, s10, OVERRIDE_0031BF60, f_0031bf60__generated),
        (oc427_fake_0031c040, 0x0031_c040, s10, OVERRIDE_0031C040, f_0031c040__generated),
        (oc427_fake_003215f8, 0x0032_15f8, s10, OVERRIDE_003215F8, f_003215f8__generated),
        (oc427_fake_003506d8, 0x0035_06d8, s11, OVERRIDE_003506D8, f_003506d8__generated),
        (oc427_fake_00416210, 0x0041_6210, s15, OVERRIDE_00416210, f_00416210__generated),
        (oc427_fake_0041605c, 0x0041_605c, s15, OVERRIDE_0041605C, f_0041605c__generated),
        (oc427_fake_0040d758, 0x0040_d758, s15, OVERRIDE_0040D758, f_0040d758__generated),
        (oc427_fake_0040da10, 0x0040_da10, s15, OVERRIDE_0040DA10, f_0040da10__generated),
        (oc427_fake_00123128, 0x0012_3128, s00, OVERRIDE_00123128, f_00123128__generated),
        (oc427_fake_002742e0, 0x0027_42e0, s07, OVERRIDE_002742E0, f_002742e0__generated),
        (oc427_fake_0031d790, 0x0031_d790, s10, OVERRIDE_0031D790, f_0031d790__generated),
        (oc427_fake_00317e50, 0x0031_7e50, s10, OVERRIDE_00317E50, f_00317e50__generated),
    }
}
