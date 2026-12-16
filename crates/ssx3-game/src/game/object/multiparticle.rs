//! `src/object/multiparticle.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::r32;

use crate::call::call_ptr;
use crate::call::guest;

use crate::call::Frame;

use crate::events::back_edge_unwinds;
use crate::events::deliver_event_here;
use crate::events::event_due;

pub(crate) use crate::game::fe::fepopup::at as at_2;
pub(crate) use crate::game::fe::fepopup::ld;
pub(crate) use crate::game::fe::fepopup::lw_9 as lw_3;
pub(crate) use crate::game::fe::fepopup::sw_4 as sw;

use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (0x0035_8998, rail_man_enable_rail, "RailMan_EnableRail"),
    (0x0035_8780, rail_man_disable_rail, "RailMan_DisableRail"),
];

// ---------------------------------------------------------------------------
// Callees and fixed addresses.

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// AnimCombo_v52 (0x00359140).

/// `cAnimCombo` fields used here.
pub(crate) mod anim_combo {}

// ---------------------------------------------------------------------------
// Particles / modifiers.

// ---------------------------------------------------------------------------
// Animation objects.

// ---------------------------------------------------------------------------
// Rail manager.

/// `void func_00358998(void* railman, int idx)` (0x358998): enable rail
/// `idx`: fetch its part from the world, disable each collider node's box
/// (inserted into the spatial hash), then mark the reference unused
/// (`-1`).
pub fn rail_man_enable_rail(c: &mut Cpu) {
    let frame = Frame::open(c, 0xc0);
    'b_358a24: {
        'b_358a00: {
            c.cycles += 24;
            frame.save(c, S1, 0x90);
            frame.save(c, S6, 0x40);
            c.g[S1][0] = c.g[A1][0];
            c.g[S6][0] = c.g[A0][0];
            frame.save(c, S2, 0x80);
            frame.save(c, S3, 0x70);
            c.g[V0][0] = sx(r32(c, S1) << 2);
            frame.save(c, S4, 0x60);
            c.g[V0][0] = sx(r32(c, V0).wrapping_add(r32(c, S6)));
            frame.save(c, S5, 0x50);
            frame.save_ra(c, 0x30);
            c.swc1(20, at_2(c, SP, 0xb0));
            frame.save(c, S0, 0xa0);
            c.g[RA][0] = sx(0x003589d8);
            c.g[S0][0] = lw_3(c, at_2(c, V0, 0x18));
            if call_ptr(c, 0x002d1bd8, 0x003589d8).is_err() {
                return;
            }
            c.g[A0][0] = lw_3(c, r32(c, V0));
            c.g[V0][0] = c.g[S0][0] & 0xff;
            c.g[V1][0] = lw_3(c, at_2(c, A0, 0x8));
            c.g[V0][0] = sx(r32(c, V0) << 2);
            c.g[V0][0] = sx(r32(c, V0).wrapping_add(r32(c, V1)));
            c.g[V1][0] = lw_3(c, r32(c, V0));
            if c.g[V1][0] != 0u64 {
                c.g[A0][0] = lw_3(c, at_2(c, V1, 0x44));
                break 'b_358a00;
            } else {
                c.cycles += 2;
                let t = true;
                c.g[S4][0] = 0u64;
                if t {
                    break 'b_358a24;
                } else {
                    break 'b_358a00;
                }
            }
        }
        'b_358a20: {
            c.cycles += 7;
            c.g[V0][0] = sx(r32(c, S0) >> 8);
            c.g[V0][0] = sx(r32(c, V0) << 2);
            c.g[V0][0] = sx(r32(c, V0).wrapping_add(r32(c, A0)));
            c.g[V1][0] = lw_3(c, r32(c, V0));
            c.g[V0][0] = sx(r32(c, V1) >> 8);
            let t = c.g[V0][0] != 0u64;
            c.g[V0][0] = sx(r32(c, V0) << 2);
            if t {
                break 'b_358a20;
            } else {
                c.cycles += 1;
                c.g[V0][0] = 0u64;
                break 'b_358a20;
            }
        }
        c.cycles += 1;
        c.g[S4][0] = c.g[V0][0];
        break 'b_358a24;
    }
    'b_358ae8: {
        c.cycles += 5;
        c.g[S5][0] = sx(r32(c, S1) << 2);
        c.g[V0][0] = lw_3(c, at_2(c, S4, 0x20));
        c.g[S1][0] = lw_3(c, at_2(c, S4, 0x24));
        let t = (c.g[V0][0] as i64) <= 0;
        c.g[S2][0] = 0u64;
        if t {
            break 'b_358ae8;
        } else {
            c.cycles += 4;
            c.g[AT][0] = 0x3f800000;
            c.mtc1(1, 20);
            c.g[S3][0] = 0xffffffffffffffff;
            'l_358a48: loop {
                c.cycles += 40;
                c.lwc1(1, at_2(c, S1, 0x6c));
                c.g[S2][0] = sx(at_2(c, S2, 0x1));
                c.swc1(1, r32(c, SP));
                c.lwc1(0, at_2(c, S1, 0x70));
                c.swc1(0, at_2(c, SP, 0x4));
                c.lwc1(1, at_2(c, S1, 0x74));
                c.swc1(20, at_2(c, SP, 0xc));
                c.swc1(1, at_2(c, SP, 0x8));
                c.lwc1(0, at_2(c, S1, 0x78));
                c.swc1(0, at_2(c, SP, 0x10));
                c.lwc1(1, at_2(c, S1, 0x7c));
                c.swc1(1, at_2(c, SP, 0x14));
                c.lwc1(0, at_2(c, S1, 0x80));
                c.swc1(20, at_2(c, SP, 0x1c));
                c.g[RA][0] = sx(0x00358a88);
                c.swc1(0, at_2(c, SP, 0x18));
                if call_ptr(c, 0x002d1be0, 0x00358a88).is_err() {
                    return;
                }
                c.g[S0][0] = c.g[V0][0];
                c.g[A0][0] = sx(at_2(c, SP, 0x20));
                c.g[RA][0] = sx(0x00358a98);
                c.g[A1][0] = c.g[SP][0];
                if call_ptr(c, 0x00328f28, 0x00358a98).is_err() {
                    return;
                }
                c.g[V0][0] = lw_3(c, at_2(c, SP, 0x24));
                c.g[V1][0] = sx(at_2(c, S0, 0x50));
                c.g[A1][0] = lw_3(c, at_2(c, SP, 0x28));
                c.g[A2][0] = c.g[S1][0];
                c.g[V0][0] = ((c.g[S3][0] as i64) < (c.g[V0][0] as i64)) as u64;
                c.g[T0][0] = lw_3(c, at_2(c, SP, 0x2c));
                if c.g[V0][0] != 0 {
                    c.g[V1][0] = c.g[S0][0];
                }
                c.g[A1][0] = ((c.g[S3][0] as i64) < (c.g[A1][0] as i64)) as u64;
                c.g[A0][0] = sx(at_2(c, V1, 0x28));
                c.g[T0][0] = ((c.g[S3][0] as i64) < (c.g[T0][0] as i64)) as u64;
                if c.g[A1][0] != 0 {
                    c.g[A0][0] = c.g[V1][0];
                }
                c.g[A3][0] = sx(at_2(c, SP, 0x20));
                c.g[V0][0] = sx(at_2(c, A0, 0x14));
                c.g[A1][0] = 0x2;
                c.g[RA][0] = sx(0x00358ad8);
                if c.g[T0][0] == 0 {
                    c.g[A0][0] = c.g[V0][0];
                }
                if call_ptr(c, 0x00328c20, 0x00358ad8).is_err() {
                    return;
                }
                c.g[V0][0] = lw_3(c, at_2(c, S4, 0x20));
                c.g[V0][0] = ((c.g[S2][0] as i64) < (c.g[V0][0] as i64)) as u64;
                let t = c.g[V0][0] != 0u64;
                c.g[S1][0] = lw_3(c, at_2(c, S1, 0x64));
                if t {
                    if event_due(c) {
                        deliver_event_here(c, 0x00358a48);
                    }
                    continue 'l_358a48;
                } else {
                    break 'b_358ae8;
                }
            }
        }
    }
    c.cycles += 15;
    c.g[V1][0] = sx(r32(c, S5).wrapping_add(r32(c, S6)));
    c.g[V0][0] = 0xffffffffffff0000;
    c.g[V0][0] = c.g[V0][0] | 0xffff;
    frame.restore(c, S0, 0xa0);
    frame.restore(c, S1, 0x90);
    frame.restore(c, S2, 0x80);
    frame.restore(c, S3, 0x70);
    frame.restore(c, S4, 0x60);
    frame.restore(c, S5, 0x50);
    frame.restore(c, S6, 0x40);
    c.g[RA][0] = ld(c, at_2(c, SP, 0x30));
    c.lwc1(20, at_2(c, SP, 0xb0));
    sw(c, at_2(c, V1, 0x18), c.g[V0][0]);
    let t = c.g[RA][0] as u32;
    c.g[SP][0] = sx(at_2(c, SP, 0xc0));
    c.pc = t;
    return;
}

// -------------------------------------------- MultiParticle_EmitAtInstances

// ---------------------------------------------------------------------------
// SplineModifier_ctor (0x359460)
// ---------------------------------------------------------------------------

// AnimSpeed2 (float)

// CurrTime2 (float)

// ToTime2 (float): the clamp

// AnimActive2 (byte)

// AnimComplete2 (byte)

// Stop (byte)

// AnimType: the object the step runs on

// Delay (int, frames to wait)

// CurrTime: the frame time

// FrameEnd (float)

// FrameStart (float)

// Flags (halfword)

/// `RailMan_DisableRail` (0x00358780): the normal entry, converted from the generated body
/// (a `match pc` / labelled-block body: every register, cycle and call kept).
/// Any other `pc` (a resume after an unwound callee or event) runs the
/// generated body (at install: its `__generated` alias).
pub fn rail_man_disable_rail(c: &mut Cpu) {
    if c.pc != 0x00358780 {
        return rail_man_disable_rail_resume(c);
    }
    guest(c, |c| {
        let mut pc: u32 = 0x00358780;
        loop {
            match pc {
                0x00358780 => {
                    c.cycles += 20;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xa0));
                    c.g[A1][0] = sx((c.g[A1][0] as u32) << 2);
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x30), c.g[RA][0]);
                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x90));
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.g[RA][0] = sx(0x003587b0);
                    c.g[S0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x18));
                    call_ptr(c, 0x002d1bd8, 0x003587b0)?;
                    c.g[A0][0] = c.lw(c.g[V0][0] as u32);
                    c.g[V0][0] = c.g[S0][0] & 0xff;
                    c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V1][0] = c.lw(c.g[V0][0] as u32);

                    if c.g[V1][0] != 0u64 {
                        c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x44));
                        pc = 0x003587d8;
                        continue;
                    }
                    pc = 0x003587d0;
                    continue;
                }
                0x003587d0 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[S4][0] = 0u64;
                    if t {
                        pc = 0x003587fc;
                        continue;
                    }
                    pc = 0x003587d8;
                    continue;
                }
                0x003587d8 => {
                    c.cycles += 7;
                    c.g[V0][0] = sx((c.g[S0][0] as u32) >> 8);
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                    c.g[V0][0] = sx((c.g[V1][0] as u32) >> 8);
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    if t {
                        pc = 0x003587f8;
                        continue;
                    }
                    pc = 0x003587f4;
                    continue;
                }
                0x003587f4 => {
                    c.cycles += 1;
                    c.g[V0][0] = 0u64;
                    pc = 0x003587f8;
                    continue;
                }
                0x003587f8 => {
                    c.cycles += 1;
                    c.g[S4][0] = c.g[V0][0];
                    pc = 0x003587fc;
                    continue;
                }
                0x003587fc => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x20));
                    c.g[S2][0] = 0u64;
                    let t = (c.g[V0][0] as i64) <= 0;
                    c.g[S1][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x24));
                    if t {
                        pc = 0x00358970;
                        continue;
                    }
                    pc = 0x0035880c;
                    continue;
                }
                0x0035880c => {
                    c.cycles += 3;
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 20);
                    c.g[S3][0] = 0xffffffffffffffff;
                    pc = 0x00358818;
                    continue;
                }
                0x00358818 => {
                    c.cycles += 44;
                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x6c));
                    c.swc1(0, c.g[SP][0] as u32);
                    c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x70));
                    c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x4));
                    c.lwc1(2, (c.g[S1][0] as u32).wrapping_add(0x74));
                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0xc));
                    c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x8));
                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x78));
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x7c));
                    c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x14));
                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x80));
                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x1c));
                    c.g[RA][0] = sx(0x00358854);
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x18));
                    call_ptr(c, 0x002d1be0, 0x00358854)?;
                    c.g[S0][0] = c.g[V0][0];
                    c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xa0));
                    c.g[A1][0] = c.g[SP][0];
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                    c.g[RA][0] = sx(0x00358870);
                    c.sw((c.g[S0][0] as u32).wrapping_add(0xa0), c.g[V0][0]);
                    call_ptr(c, 0x00328f28, 0x00358870)?;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x24));
                    c.g[V1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x50));
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x28));
                    c.g[A1][0] = 0x2;
                    c.g[V0][0] = ((c.g[S3][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x2c));
                    if c.g[V0][0] != 0 {
                        c.g[V1][0] = c.g[S0][0];
                    }
                    c.g[A0][0] = ((c.g[S3][0] as i64) < (c.g[A0][0] as i64)) as u64;
                    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x28));
                    c.g[T0][0] = ((c.g[S3][0] as i64) < (c.g[T0][0] as i64)) as u64;
                    if c.g[A0][0] != 0 {
                        c.g[V0][0] = c.g[V1][0];
                    }
                    c.g[A2][0] = c.g[S1][0];
                    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x14));
                    c.g[A3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                    if c.g[T0][0] != 0 {
                        c.g[S0][0] = c.g[V0][0];
                    }
                    c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    c.g[RA][0] = sx(0x003588b8);
                    c.g[T0][0] = c.g[S0][0];
                    call_ptr(c, 0x003284b8, 0x003588b8)?;
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);

                    if c.g[V0][0] != 0u64 {
                        c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                        pc = 0x0035891c;
                        continue;
                    }
                    pc = 0x003588c8;
                    continue;
                }
                0x003588c8 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));

                    if c.g[V0][0] != 0u64 {
                        c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                        pc = 0x0035891c;
                        continue;
                    }
                    pc = 0x003588d4;
                    continue;
                }
                0x003588d4 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));

                    if c.g[V0][0] != 0u64 {
                        c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                        pc = 0x0035891c;
                        continue;
                    }
                    pc = 0x003588e0;
                    continue;
                }
                0x003588e0 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xc));

                    if c.g[V0][0] != 0u64 {
                        c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                        pc = 0x0035891c;
                        continue;
                    }
                    pc = 0x003588ec;
                    continue;
                }
                0x003588ec => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x10));

                    if c.g[V0][0] != 0u64 {
                        c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                        pc = 0x0035891c;
                        continue;
                    }
                    pc = 0x003588f8;
                    continue;
                }
                0x003588f8 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x14));

                    if c.g[V0][0] != 0u64 {
                        c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                        pc = 0x0035891c;
                        continue;
                    }
                    pc = 0x00358904;
                    continue;
                }
                0x00358904 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x18));
                    let t = c.g[V0][0] != 0u64;
                    c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                    if t {
                        pc = 0x0035891c;
                        continue;
                    }
                    pc = 0x00358910;
                    continue;
                }
                0x00358910 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x1c));
                    let t = c.g[V0][0] == 0u64;

                    if t {
                        pc = 0x00358924;
                        continue;
                    }
                    pc = 0x0035891c;
                    continue;
                }
                0x0035891c => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x0035894c;
                        continue;
                    }
                    pc = 0x00358924;
                    continue;
                }
                0x00358924 => {
                    c.cycles += 3;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                    c.g[A0][0] = 0u64;
                    pc = 0x00358930;
                    continue;
                }
                0x00358930 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[V0][0] != 0u64;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                    if t {
                        if back_edge_unwinds(c, 0x0035891c) {
                            return Ok(());
                        }
                        pc = 0x0035891c;
                        continue;
                    }
                    pc = 0x0035893c;
                    continue;
                }
                0x0035893c => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[A0][0] as i64) < 3i64) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x4));
                    if t {
                        if back_edge_unwinds(c, 0x00358930) {
                            return Ok(());
                        }
                        pc = 0x00358930;
                        continue;
                    }
                    pc = 0x00358948;
                    continue;
                }
                0x00358948 => {
                    c.cycles += 1;
                    c.g[V0][0] = 0x1;
                    pc = 0x0035894c;
                    continue;
                }
                0x0035894c => {
                    c.cycles += 2;

                    if c.g[V0][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x20));
                        pc = 0x00358964;
                        continue;
                    }
                    pc = 0x00358954;
                    continue;
                }
                0x00358954 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0035895c);
                    c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    call_ptr(c, 0x00317e50, 0x0035895c)?;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x10), 0u64);
                    c.g[V0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x20));
                    pc = 0x00358964;
                    continue;
                }
                0x00358964 => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[S2][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[S1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x64));
                    if t {
                        if back_edge_unwinds(c, 0x00358818) {
                            return Ok(());
                        }
                        pc = 0x00358818;
                        continue;
                    }
                    pc = 0x00358970;
                    continue;
                }
                0x00358970 => {
                    c.cycles += 9;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x30));
                    c.lwc1(20, (c.g[SP][0] as u32).wrapping_add(0x90));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xa0));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x00358780, 0x00358994);
                    return Ok(());
                }
            }
        }
    });
}

/// Native resume of `rail_man_disable_rail` (converted from the `generated` body): any entry
/// other than 0x00358780, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn rail_man_disable_rail_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x00358780 => {
                    c.cycles += 20;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xa0));
                    c.g[A1][0] = sx((c.g[A1][0] as u32) << 2);
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x30), c.g[RA][0]);
                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x90));
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.g[RA][0] = sx(0x003587b0);
                    c.g[S0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x18));
                    call_ptr(c, 0x002d1bd8, 0x003587b0)?;
                    c.g[A0][0] = c.lw(c.g[V0][0] as u32);
                    c.g[V0][0] = c.g[S0][0] & 0xff;
                    c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V1][0] = c.lw(c.g[V0][0] as u32);

                    if c.g[V1][0] != 0u64 {
                        c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x44));
                        pc = 0x003587d8;
                        continue;
                    }
                    pc = 0x003587d0;
                    continue;
                }
                0x003587d0 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[S4][0] = 0u64;
                    if t {
                        pc = 0x003587fc;
                        continue;
                    }
                    pc = 0x003587d8;
                    continue;
                }
                0x003587d8 => {
                    c.cycles += 7;
                    c.g[V0][0] = sx((c.g[S0][0] as u32) >> 8);
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                    c.g[V0][0] = sx((c.g[V1][0] as u32) >> 8);
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    if t {
                        pc = 0x003587f8;
                        continue;
                    }
                    pc = 0x003587f4;
                    continue;
                }
                0x003587f4 => {
                    c.cycles += 1;
                    c.g[V0][0] = 0u64;
                    pc = 0x003587f8;
                    continue;
                }
                0x003587f8 => {
                    c.cycles += 1;
                    c.g[S4][0] = c.g[V0][0];
                    pc = 0x003587fc;
                    continue;
                }
                0x003587fc => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x20));
                    c.g[S2][0] = 0u64;
                    let t = (c.g[V0][0] as i64) <= 0;
                    c.g[S1][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x24));
                    if t {
                        pc = 0x00358970;
                        continue;
                    }
                    pc = 0x0035880c;
                    continue;
                }
                0x0035880c => {
                    c.cycles += 3;
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 20);
                    c.g[S3][0] = 0xffffffffffffffff;
                    pc = 0x00358818;
                    continue;
                }
                0x00358818 => {
                    c.cycles += 44;
                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x6c));
                    c.swc1(0, c.g[SP][0] as u32);
                    c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x70));
                    c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x4));
                    c.lwc1(2, (c.g[S1][0] as u32).wrapping_add(0x74));
                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0xc));
                    c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x8));
                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x78));
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x7c));
                    c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x14));
                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x80));
                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x1c));
                    c.g[RA][0] = sx(0x00358854);
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x18));
                    call_ptr(c, 0x002d1be0, 0x00358854)?;
                    c.g[S0][0] = c.g[V0][0];
                    c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xa0));
                    c.g[A1][0] = c.g[SP][0];
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                    c.g[RA][0] = sx(0x00358870);
                    c.sw((c.g[S0][0] as u32).wrapping_add(0xa0), c.g[V0][0]);
                    call_ptr(c, 0x00328f28, 0x00358870)?;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x24));
                    c.g[V1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x50));
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x28));
                    c.g[A1][0] = 0x2;
                    c.g[V0][0] = ((c.g[S3][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x2c));
                    if c.g[V0][0] != 0 {
                        c.g[V1][0] = c.g[S0][0];
                    }
                    c.g[A0][0] = ((c.g[S3][0] as i64) < (c.g[A0][0] as i64)) as u64;
                    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x28));
                    c.g[T0][0] = ((c.g[S3][0] as i64) < (c.g[T0][0] as i64)) as u64;
                    if c.g[A0][0] != 0 {
                        c.g[V0][0] = c.g[V1][0];
                    }
                    c.g[A2][0] = c.g[S1][0];
                    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x14));
                    c.g[A3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                    if c.g[T0][0] != 0 {
                        c.g[S0][0] = c.g[V0][0];
                    }
                    c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    c.g[RA][0] = sx(0x003588b8);
                    c.g[T0][0] = c.g[S0][0];
                    call_ptr(c, 0x003284b8, 0x003588b8)?;
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);

                    if c.g[V0][0] != 0u64 {
                        c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                        pc = 0x0035891c;
                        continue;
                    }
                    pc = 0x003588c8;
                    continue;
                }
                0x003588c8 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));

                    if c.g[V0][0] != 0u64 {
                        c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                        pc = 0x0035891c;
                        continue;
                    }
                    pc = 0x003588d4;
                    continue;
                }
                0x003588d4 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));

                    if c.g[V0][0] != 0u64 {
                        c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                        pc = 0x0035891c;
                        continue;
                    }
                    pc = 0x003588e0;
                    continue;
                }
                0x003588e0 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xc));

                    if c.g[V0][0] != 0u64 {
                        c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                        pc = 0x0035891c;
                        continue;
                    }
                    pc = 0x003588ec;
                    continue;
                }
                0x003588ec => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x10));

                    if c.g[V0][0] != 0u64 {
                        c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                        pc = 0x0035891c;
                        continue;
                    }
                    pc = 0x003588f8;
                    continue;
                }
                0x003588f8 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x14));

                    if c.g[V0][0] != 0u64 {
                        c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                        pc = 0x0035891c;
                        continue;
                    }
                    pc = 0x00358904;
                    continue;
                }
                0x00358904 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x18));
                    let t = c.g[V0][0] != 0u64;
                    c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                    if t {
                        pc = 0x0035891c;
                        continue;
                    }
                    pc = 0x00358910;
                    continue;
                }
                0x00358910 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x1c));
                    let t = c.g[V0][0] == 0u64;

                    if t {
                        pc = 0x00358924;
                        continue;
                    }
                    pc = 0x0035891c;
                    continue;
                }
                0x0035891c => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x0035894c;
                        continue;
                    }
                    pc = 0x00358924;
                    continue;
                }
                0x00358924 => {
                    c.cycles += 3;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                    c.g[A0][0] = 0u64;
                    pc = 0x00358930;
                    continue;
                }
                0x00358930 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[V0][0] != 0u64;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                    if t {
                        if back_edge_unwinds(c, 0x0035891c) {
                            return Ok(());
                        }
                        pc = 0x0035891c;
                        continue;
                    }
                    pc = 0x0035893c;
                    continue;
                }
                0x0035893c => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[A0][0] as i64) < 3i64) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x4));
                    if t {
                        if back_edge_unwinds(c, 0x00358930) {
                            return Ok(());
                        }
                        pc = 0x00358930;
                        continue;
                    }
                    pc = 0x00358948;
                    continue;
                }
                0x00358948 => {
                    c.cycles += 1;
                    c.g[V0][0] = 0x1;
                    pc = 0x0035894c;
                    continue;
                }
                0x0035894c => {
                    c.cycles += 2;

                    if c.g[V0][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x20));
                        pc = 0x00358964;
                        continue;
                    }
                    pc = 0x00358954;
                    continue;
                }
                0x00358954 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0035895c);
                    c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    call_ptr(c, 0x00317e50, 0x0035895c)?;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x10), 0u64);
                    c.g[V0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x20));
                    pc = 0x00358964;
                    continue;
                }
                0x00358964 => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[S2][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[S1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x64));
                    if t {
                        if back_edge_unwinds(c, 0x00358818) {
                            return Ok(());
                        }
                        pc = 0x00358818;
                        continue;
                    }
                    pc = 0x00358970;
                    continue;
                }
                0x00358970 => {
                    c.cycles += 9;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x30));
                    c.lwc1(20, (c.g[SP][0] as u32).wrapping_add(0x90));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xa0));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x00358780, 0x00358994);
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

    use crate::difftest::fakes::machine;

    use crate::difftest::DATA;

    pub(crate) use crate::game::fe::fepopup::tests::base_14 as base_6;
    pub(crate) use crate::game::fe::fepopup::tests::check_all_3 as check_all;

    use ssx3_ee as ee;

    // gp - 0x4618: the 0.01 gain step

    // -----------------------------------------------------------------------
    // 0x359228 AnimDelta_ctor.

    pub(crate) const RAIL_MAN: u32 = DATA + 0x1_0000;

    pub(crate) const RAIL_REF: u32 = DATA + 0x1_1000;

    pub(crate) const RAIL_PART: u32 = DATA + 0x1_2000;

    pub(crate) const RAIL_NODE: u32 = DATA + 0x1_3000;

    #[test]
    fn rail_man_enable_rail_matches() {
        check_all(
            ee::s11::f_00358998__generated,
            rail_man_enable_rail,
            24,
            &|c, seed| {
                let mut r = base_6(c, seed, 0x3589_98, 8);
                c.g[A0][0] = sx(RAIL_MAN);
                c.g[A1][0] = sx(seed % 3);
                // `railman+0x18` is an array of 8-byte references whose object
                // (a multi-part) yields the collider list.
                c.bus.write32(RAIL_MAN + 0x18 + (seed % 3) * 8, RAIL_REF);
                c.bus.write32(RAIL_MAN + 0x1c + (seed % 3) * 8, 0);
                c.bus.write32(RAIL_PART, RAIL_NODE);
                c.bus
                    .write32(RAIL_PART + 0x4, if seed % 2 == 0 { 0 } else { 2 });
                c.bus.write32(
                    RAIL_NODE + 0x64,
                    if seed % 2 == 0 { 0 } else { RAIL_NODE + 0x100 },
                );
                for i in 0..6 {
                    c.bus.write32(RAIL_NODE + 0x6c + 4 * i, r.f32(10.0));
                }
            },
        );
    }

    // -------------------------------------------- MultiParticle_EmitAtInstances

    #[test]
    fn rail_man_disable_rail_matches() {
        check(
            ee::s11::f_00358780__generated,
            rail_man_disable_rail,
            200,
            &|c, seed| {
                machine(c, seed, 0x8780, 0);
                c.g[A0][0] = DATA as u64;
                c.g[A1][0] = (seed % 2) as u64;
                c.pc = 0x00358780;
            },
        );
    }
}
