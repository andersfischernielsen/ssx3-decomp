//! `src/object/splinemodifier.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::r32;

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;
use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;
use crate::events::back_edge_unwinds;
use crate::events::deliver_event_here;
use crate::events::event_due;
pub(crate) use crate::game::fe::feasyncfile::low_2 as low;

pub(crate) use crate::game::render::lightman::addu;
pub(crate) use crate::game::render::lightman::gp;
pub(crate) use crate::game::render::lightman::off;
pub(crate) use crate::game::render::lightman::Oc49Mem;
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::call_indirect;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::vu0::Src;

use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x0035_b418,
        multi_spline_modifier_v11,
        "MultiSplineModifier_v11",
    ),
    (0x0035_b708, rail_modifier_ctor, "RailModifier_ctor"),
    (
        0x0035_a5f8,
        multi_spline_modifier_insert_node_instances,
        "MultiSplineModifier_InsertNodeInstances",
    ),
    (0x0035_bd70, rail_modifier_dtor, "RailModifier_v01"),
    (
        0x0035_a118,
        multispline_modifier_ctor_2,
        "MultiSplineModifier_ctor_2",
    ),
    (
        0x0035_a780,
        multi_spline_modifier_remove_node_instances,
        "MultiSplineModifier_RemoveNodeInstances",
    ),
    (0x0035_ba88, rail_modifier_ctor_2, "RailModifier_ctor_2"),
];

// ---------------------------------------------------------------------------
// Intra-shard callees the generator called directly (its `jal` aliases).

pub(crate) mod callee {

    pub(crate) use crate::game::render::lightman::callee::MULTI_SPLINE_MODIFIER_DEBUG_DRAW_PATH;
    pub(crate) use crate::game::render::lightman::callee::SPATIAL_HASH_UPDATE;

    pub(crate) use crate::game::render::lightman::callee::WORLD_GET_NASH;
}

/// `MultiSplineModifier` fields: the element array (`+0x3c`, stride 0x60) and
/// instance pointer array (`+0x44`) are parallel; the box is `{min, max}` at
/// `+0x30`/`+0x40`.
pub(crate) mod spline {

    pub const COUNT: u32 = 0x4;

    pub const DIRTY: u32 = 0x30;

    pub const BOXES: u32 = 0x3c;

    pub const INSTS: u32 = 0x44;

    pub const MODEL: u32 = 0x40;

    pub const MODE: u32 = 0x38;

    pub const FOLLOW: u32 = 0x1c;

    pub const RADIUS: u32 = 0x18;

    pub const ELEM_SIZE: u32 = 0x60;
}

/// `void MultiSplineModifier_v24(MultiSplineModifier *self)` (0x0035a918):
/// rebuild when dirty, then for every element recompute the world-space box
/// from the instance position and update the instance and spatial hash.
pub fn multi_spline_modifier_v24(c: &mut Cpu) {
    use spline::*;
    guest(c, |c| {
        c.cycles += 11;
        let frame = Frame::open(c, 0xc0);
        frame.save(c, S3, 0x80);
        frame.save(c, S0, 0xb0);
        frame.save(c, S1, 0xa0);
        frame.save(c, S2, 0x90);
        frame.save(c, S4, 0x70);
        c.g[S3][0] = c.g[A0][0];
        frame.save_ra(c, 0x60);
        c.g[V0][0] = c.ldw(off(c.g[S3][0] as u32, DIRTY));
        if c.g[V0][0] == 0 {
            c.g[V0][0] = c.ldw(off(c.g[S3][0] as u32, COUNT));
        } else {
            c.cycles += 6;
            c.g[V0][0] = c.ldw(c.g[S3][0] as u32);
            c.g[A0][0] = c.ldh(off(c.g[V0][0] as u32, 0x18));
            c.g[V1][0] = c.ldw(off(c.g[V0][0] as u32, 0x1c));
            let target = c.g[V1][0] as u32;
            c.g[A0][0] = addu(c.g[S3][0], c.g[A0][0]);
            call_ptr(c, target, 0x0035_a958)?;
            c.g[V0][0] = c.ldw(off(c.g[S3][0] as u32, COUNT));
        }
        c.cycles += 4;
        c.g[S4][0] = 1;
        c.g[V0][0] = ((c.g[S4][0] as i64) < (c.g[V0][0] as i64)) as u64;
        let no_elems = c.g[V0][0] == 0;
        frame.restore(c, S0, 0xb0);
        if !no_elems {
            c.cycles += 1;
            c.g[S1][0] = ELEM_SIZE as u64;
            loop {
                c.cycles += 80;
                c.g[A1][0] = c.ldw(off(c.g[S3][0] as u32, BOXES));
                c.mult(0, S1, S4, S1);
                c.lwc1(0, off(c.g[S3][0] as u32, RADIUS));
                c.g[A0][0] = c.ldw(off(c.g[S3][0] as u32, INSTS));
                c.g[S2][0] = sx((c.g[S4][0] as u32) << 2);
                c.g[S4][0] = sx(off(c.g[S4][0] as u32, 1));
                c.g[A0][0] = addu(c.g[S2][0], c.g[A0][0]);
                c.g[A1][0] = addu(c.g[S1][0], c.g[A1][0]);
                c.lq(2, off(c.g[A1][0] as u32, 0x30));
                c.sq(2, c.g[SP][0] as u32);
                c.lq(3, off(c.g[A1][0] as u32, 0x40));
                c.swc1(0, off(c.g[SP][0] as u32, 0x28));
                c.swc1(0, off(c.g[SP][0] as u32, 0x20));
                c.swc1(0, off(c.g[SP][0] as u32, 0x24));
                c.sq(3, off(c.g[SP][0] as u32, 0x10));
                c.stw(off(c.g[SP][0] as u32, 0x2c), 0);
                c.g[V1][0] = c.ldw(c.g[A0][0] as u32);
                c.lq(2, off(c.g[V1][0] as u32, 0x40));
                c.sq(2, off(c.g[SP][0] as u32, 0x40));
                c.lqc2(3, off(c.g[SP][0] as u32, 0x40));
                c.lqc2(4, off(c.g[SP][0] as u32, 0x20));
                c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
                c.sqc2(5, off(c.g[SP][0] as u32, 0x50));
                c.lq(2, off(c.g[SP][0] as u32, 0x50));
                c.sq(2, off(c.g[SP][0] as u32, 0x30));
                c.sq(2, off(c.g[A1][0] as u32, 0x30));
                c.g[V1][0] = c.ldw(off(c.g[S3][0] as u32, INSTS));
                c.g[A1][0] = c.ldw(off(c.g[S3][0] as u32, BOXES));
                c.g[V1][0] = addu(c.g[S2][0], c.g[V1][0]);
                c.g[A0][0] = c.ldw(c.g[V1][0] as u32);
                c.g[A1][0] = addu(c.g[S1][0], c.g[A1][0]);
                c.lq(2, off(c.g[A0][0] as u32, 0x40));
                c.sq(2, off(c.g[SP][0] as u32, 0x40));
                c.lqc2(3, off(c.g[SP][0] as u32, 0x40));
                c.lqc2(4, off(c.g[SP][0] as u32, 0x20));
                c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                c.sqc2(5, off(c.g[SP][0] as u32, 0x50));
                c.lq(2, off(c.g[SP][0] as u32, 0x50));
                c.sq(2, off(c.g[SP][0] as u32, 0x30));
                c.sq(2, off(c.g[A1][0] as u32, 0x40));
                c.g[V1][0] = c.ldw(off(c.g[S3][0] as u32, INSTS));
                c.g[V1][0] = addu(c.g[S2][0], c.g[V1][0]);
                c.g[S0][0] = c.ldw(c.g[V1][0] as u32);
                callee::WORLD_GET_NASH.call(c, 0x0035_aa20)?;
                c.g[A3][0] = c.ldw(off(c.g[S3][0] as u32, BOXES));
                c.g[A0][0] = c.g[V0][0];
                c.g[A2][0] = c.g[S0][0];
                c.g[A1][0] = 0;
                c.g[A3][0] = addu(c.g[A3][0], c.g[S1][0]);
                c.g[T0][0] = c.g[SP][0];
                c.g[A3][0] = sx(off(c.g[A3][0] as u32, 0x30));
                callee::SPATIAL_HASH_UPDATE.call(c, 0x0035_aa40)?;
                c.g[V0][0] = c.ldw(off(c.g[S3][0] as u32, BOXES));
                c.g[V1][0] = c.ldw(off(c.g[S3][0] as u32, INSTS));
                c.g[V0][0] = addu(c.g[S1][0], c.g[V0][0]);
                c.g[V0][0] = sx(off(c.g[V0][0] as u32, 0x30));
                c.g[V1][0] = addu(c.g[S2][0], c.g[V1][0]);
                c.lwc1(0, c.g[V0][0] as u32);
                c.g[A0][0] = c.ldw(c.g[V1][0] as u32);
                c.swc1(0, off(c.g[A0][0] as u32, 0x60));
                c.lwc1(1, off(c.g[V0][0] as u32, 4));
                c.swc1(1, off(c.g[A0][0] as u32, 0x64));
                c.lwc1(0, off(c.g[V0][0] as u32, 8));
                c.swc1(0, off(c.g[A0][0] as u32, 0x68));
                c.g[V0][0] = c.ldw(off(c.g[S3][0] as u32, BOXES));
                c.g[V1][0] = c.ldw(off(c.g[S3][0] as u32, INSTS));
                c.g[S1][0] = addu(c.g[S1][0], c.g[V0][0]);
                c.g[S1][0] = sx(off(c.g[S1][0] as u32, 0x40));
                c.g[S2][0] = addu(c.g[S2][0], c.g[V1][0]);
                c.lwc1(0, c.g[S1][0] as u32);
                c.g[V1][0] = c.ldw(c.g[S2][0] as u32);
                c.swc1(0, off(c.g[V1][0] as u32, 0x6c));
                c.lwc1(1, off(c.g[S1][0] as u32, 4));
                c.swc1(1, off(c.g[V1][0] as u32, 0x70));
                c.lwc1(0, off(c.g[S1][0] as u32, 8));
                c.swc1(0, off(c.g[V1][0] as u32, 0x74));
                c.g[V0][0] = c.ldw(off(c.g[S3][0] as u32, COUNT));
                c.g[V0][0] = ((c.g[S4][0] as i64) < (c.g[V0][0] as i64)) as u64;
                let more = c.g[V0][0] != 0;
                c.g[S1][0] = ELEM_SIZE as u64;
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x0035_a970);
                }
            }
            c.cycles += 1;
            frame.restore(c, S0, 0xb0);
        }
        c.cycles += 7;
        frame.restore(c, S1, 0xa0);
        frame.restore(c, S2, 0x90);
        frame.restore(c, S3, 0x80);
        frame.restore(c, S4, 0x70);
        frame.restore_ra(c, 0x60);
        frame.close(c);
        Ok(())
    })
}

/// `void MultiSplineModifier_v11(MultiSplineModifier *self)` (0x0035b418):
/// rebuild when dirty, then update every instance's box against the spatial
/// hash and select the model's vertex format.
pub fn multi_spline_modifier_v11(c: &mut Cpu) {
    use spline::*;
    guest(c, |c| {
        c.cycles += 14;
        let frame = Frame::open(c, 0xd0);
        frame.save(c, S4, 0x80);
        frame.save(c, S0, 0xc0);
        frame.save(c, S1, 0xb0);
        frame.save(c, S2, 0xa0);
        frame.save(c, S3, 0x90);
        frame.save(c, S5, 0x70);
        frame.save(c, S6, 0x60);
        frame.save(c, S7, 0x50);
        c.g[S4][0] = c.g[A0][0];
        frame.save_ra(c, 0x40);
        c.g[V0][0] = c.ldw(off(c.g[S4][0] as u32, DIRTY));
        if c.g[V0][0] == 0 {
            c.g[V1][0] = c.ldw(off(c.g[S4][0] as u32, MODEL));
        } else {
            c.cycles += 6;
            c.g[V0][0] = c.ldw(c.g[S4][0] as u32);
            c.g[A0][0] = c.ldh(off(c.g[V0][0] as u32, 0x18));
            c.g[V1][0] = c.ldw(off(c.g[V0][0] as u32, 0x1c));
            let target = c.g[V1][0] as u32;
            c.g[A0][0] = addu(c.g[S4][0], c.g[A0][0]);
            call_ptr(c, target, 0x0035_b464)?;
            c.g[V1][0] = c.ldw(off(c.g[S4][0] as u32, MODEL));
        }
        c.cycles += 6;
        c.g[S6][0] = 1;
        c.g[V0][0] = c.ldw(off(c.g[S4][0] as u32, COUNT));
        c.g[S5][0] = c.ldw(off(c.g[V1][0] as u32, 0xc));
        c.g[V0][0] = ((c.g[S6][0] as i64) < (c.g[V0][0] as i64)) as u64;
        let no_elems = c.g[V0][0] == 0;
        c.g[S7][0] = c.ldw(gp(c, 0x2a90));
        if !no_elems {
            c.cycles += 2;
            c.g[V0][0] = 0x60;
            loop {
                c.cycles += 23;
                c.g[S1][0] = c.ldw(off(c.g[S7][0] as u32, 0x10d8));
                c.mult(0, V0, S6, V0);
                c.g[S0][0] = c.ldw(off(c.g[S4][0] as u32, BOXES));
                c.g[S2][0] = c.ldh(off(c.g[S1][0] as u32, 0x2e8));
                c.g[A0][0] = c.g[SP][0];
                c.g[A1][0] = c.ldh(off(c.g[S1][0] as u32, 0x158));
                c.g[V1][0] = c.ldw(off(c.g[S1][0] as u32, 0x15c));
                c.g[S2][0] = addu(c.g[S7][0], c.g[S2][0]);
                c.g[S0][0] = addu(c.g[S0][0], c.g[V0][0]);
                c.g[A1][0] = addu(c.g[S7][0], c.g[A1][0]);
                c.g[S3][0] = sx(off(c.g[S0][0] as u32, 0x40));
                let target = c.g[V1][0] as u32;
                c.g[S0][0] = sx(off(c.g[S0][0] as u32, 0x30));
                call_ptr(c, target, 0x0035_b4bc)?;
                c.g[V0][0] = c.ldw(off(c.g[S1][0] as u32, 0x2ec));
                c.g[A1][0] = c.g[S0][0];
                c.g[A0][0] = c.g[S2][0];
                c.g[A2][0] = c.g[S3][0];
                let target = c.g[V0][0] as u32;
                c.g[A3][0] = c.g[SP][0];
                call_ptr(c, target, 0x0035_b4d4)?;
                c.g[S0][0] = c.g[V0][0];
                c.g[V0][0] = 1;
                let hit = c.g[S0][0];
                let hit_one = hit == c.g[V0][0];
                c.g[V0][0] = sx((c.g[S6][0] as u32) << 2);
                let mut skip_extra = false;
                if !hit_one {
                    c.cycles += 12;
                    c.g[V1][0] = c.ldw(off(c.g[S4][0] as u32, INSTS));
                    c.g[A3][0] = c.ldw(off(c.g[S5][0] as u32, 0xc));
                    c.g[V0][0] = addu(c.g[V0][0], c.g[V1][0]);
                    c.g[A2][0] = c.ldw(off(c.g[S4][0] as u32, MODE));
                    c.g[A1][0] = c.ldw(c.g[V0][0] as u32);
                    c.g[A0][0] = c.ldh(off(c.g[A3][0] as u32, 0x108));
                    c.g[V0][0] = c.ldw(off(c.g[A3][0] as u32, 0x10c));
                    c.g[A1][0] = sx(off(c.g[A1][0] as u32, 0x10));
                    let target = c.g[V0][0] as u32;
                    c.g[A0][0] = addu(c.g[S5][0], c.g[A0][0]);
                    call_ptr(c, target, 0x0035_b50c)?;
                    let miss = c.g[S0][0] == 0;
                    c.g[A2][0] = 0x420;
                    if miss {
                        c.cycles += 7;
                        c.g[V0][0] = c.ldw(off(c.g[S5][0] as u32, 0xc));
                        c.g[A2][0] = 0x400;
                        c.g[A1][0] = c.ldw(off(c.g[S4][0] as u32, MODE));
                        c.g[A0][0] = c.ldh(off(c.g[V0][0] as u32, 0x28));
                        c.g[V1][0] = c.ldw(off(c.g[V0][0] as u32, 0x2c));
                        let target = c.g[V1][0] as u32;
                        c.g[A0][0] = addu(c.g[S5][0], c.g[A0][0]);
                        call_ptr(c, target, 0x0035_b550)?;
                    } else {
                        c.cycles += 8;
                        c.g[V0][0] = c.ldw(off(c.g[S5][0] as u32, 0xc));
                        c.g[A1][0] = c.ldw(off(c.g[S4][0] as u32, MODE));
                        c.g[A0][0] = c.ldh(off(c.g[V0][0] as u32, 0x28));
                        c.g[V1][0] = c.ldw(off(c.g[V0][0] as u32, 0x2c));
                        let target = c.g[V1][0] as u32;
                        c.g[A0][0] = addu(c.g[S5][0], c.g[A0][0]);
                        call_ptr(c, target, 0x0035_b52c)?;
                        c.g[V0][0] = c.ldw(off(c.g[S4][0] as u32, COUNT));
                        skip_extra = true;
                    }
                }
                if !skip_extra {
                    c.cycles += 1;
                    c.g[V0][0] = c.ldw(off(c.g[S4][0] as u32, COUNT));
                }
                c.cycles += 4;
                c.g[S6][0] = sx(off(c.g[S6][0] as u32, 1));
                c.g[V0][0] = ((c.g[S6][0] as i64) < (c.g[V0][0] as i64)) as u64;
                let more = c.g[V0][0] != 0;
                c.g[V0][0] = 0x60;
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x0035_b488);
                }
            }
        }
        c.cycles += 3;
        c.g[V0][0] = c.ldw(off(c.g[S4][0] as u32, FOLLOW));
        let no_follow = c.g[V0][0] == 0;
        c.g[A1][0] = sx(off(c.g[S4][0] as u32, 0x20));
        if !no_follow {
            c.cycles += 2;
            c.g[A0][0] = sx(off(c.g[S4][0] as u32, 0x48));
            callee::MULTI_SPLINE_MODIFIER_DEBUG_DRAW_PATH.call(c, 0x0035_b578)?;
        }
        c.cycles += 11;
        frame.restore(c, S0, 0xc0);
        frame.restore(c, S1, 0xb0);
        frame.restore(c, S2, 0xa0);
        frame.restore(c, S3, 0x90);
        frame.restore(c, S4, 0x80);
        frame.restore(c, S5, 0x70);
        frame.restore(c, S6, 0x60);
        frame.restore(c, S7, 0x50);
        frame.restore_ra(c, 0x40);
        frame.close(c);
        Ok(())
    })
}

/// `fN = v`.
#[inline(always)]
pub(crate) fn setf(c: &mut Cpu, n: usize, v: FpuF32) -> FpuF32 {
    c.f[n] = v.0;
    v
}

/// `lwc1 fN, a`.
#[inline(always)]
pub(crate) fn ldf(c: &mut Cpu, n: usize, a: u32) -> FpuF32 {
    let v = Addr(a).read_fpu(c);
    setf(c, n, v)
}

/// `swc1 fN, a`.
#[inline(always)]
pub(crate) fn stf(c: &mut Cpu, n: usize, a: u32) {
    let v = FpuF32(c.f[n]);
    Addr(a).write_fpu(c, v);
}

// ---------------------------------------------------------------------------
// MultiSplineModifier_Update.

/// `lwc1 f, off(reg)`.
#[inline]
pub(crate) fn lwc1_r(c: &mut Cpu, f: usize, reg: usize, off: u32) {
    let a = low(c, reg).wrapping_add(off);
    c.lwc1(f, a);
}

/// `swc1 f, off(reg)`.
#[inline]
pub(crate) fn swc1_r(c: &mut Cpu, f: usize, reg: usize, off: u32) {
    let a = low(c, reg).wrapping_add(off);
    c.swc1(f, a);
}

// ---------------------------------------------------------------------------
// Spline modifier.

// ---------------------------------------------------------------------------
// MultiSplineModifier_UpdateNodes (0x35ac20, splinemodifier.cpp)

// ---------------------------------------------------------------------------
// SplineModifier_UpdateTransform (0x359830, splinemodifier.cpp)

pub(crate) mod spline_mod {}

// ---------------------------------------------------------------------------
// SpatialHash_Remove (0x3284b8)

// ---------------------------------------------------------------------------
// SplineModifier_Save (0x359f30)

// ------------------------------------------------ MultiSplineModifier_AddRef

// ---------------------------------------------------------------------------
// RailModifier_ctor
// ---------------------------------------------------------------------------

/// `RailModifier` fields: `+0x10`/`+0x20` its bound box (min, max), `+0x30`
/// the rail reference (id), `+0x34` the descriptor value, `+0x40` the model,
/// `+0x44` its spatial-hash entry.
pub(crate) const RAIL_MOD_BOX: u32 = 0x10;

pub(crate) const RAIL_MOD_REF: u32 = 0x30;

pub(crate) const RAIL_MOD_MODEL: u32 = 0x40;

pub(crate) const RAIL_MOD_ENTRY: u32 = 0x44;

/// The `RailModifier` vtable.
pub(crate) const RAIL_MOD_VTABLE: u32 = 0x0049_11d0;

pub(crate) const RAIL_MOD_BUILD_NODES: Callee = Callee {
    addr: 0x0035_c0e8,
    f: ee::s11::RailModifier_BuildRailNodes,
};

pub(crate) const RAIL_MOD_UPDATE_BOUNDS: Callee = Callee {
    addr: 0x0035_c040,
    f: ee::s11::RailModifier_UpdateBounds,
};

/// `RailModifier* RailModifier_ctor(void* mem, RailDesc* desc, Model*
/// model)` (0x35b708): sets up the modifier (vtable, rail reference and
/// value from `desc`); unless the model's object says otherwise (vtable
/// `+0x160`), takes the model's box grown by 100 on each side; builds the
/// rail nodes and bounds, inserts its entry into the world's spatial hash,
/// then removes each segment of its rail track from the hash (freeing hash
/// nodes left empty). Returns `mem`. Dispatcher-shaped like the original
/// (its loops can unwind and resume at their heads).
pub fn rail_modifier_ctor(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc = c.pc;
        loop {
            match pc {
                0x0035_b708 => {
                    c.cycles += 32;
                    let frame = Frame::open(c, 0xc0);
                    c.g[V0][0] = 0xffff_ffff_ffff_0000;
                    frame.save(c, S3, 0x70);
                    c.g[V1][0] = 0x49_0000;
                    frame.save(c, S1, 0x90);
                    c.g[S3][0] = c.g[A0][0];
                    frame.save(c, S0, 0xa0);
                    c.g[V1][0] = sx(RAIL_MOD_VTABLE);
                    frame.save(c, S2, 0x80);
                    c.g[V0][0] |= 0xffff;
                    frame.save(c, S4, 0x60);
                    c.g[S1][0] = sx(r32(c, S3).wrapping_add(RAIL_MOD_BOX));
                    frame.save(c, S5, 0x50);
                    frame.save_ra(c, 0x40);
                    frame.save_fpr(c, 20, 0xb0);
                    let s3 = r32(c, S3);
                    let (minus1, vt, model) = (c.g[V0][0], c.g[V1][0], c.g[A2][0]);
                    c.sw(s3.wrapping_add(RAIL_MOD_REF), minus1);
                    c.sw(s3.wrapping_add(8), vt);
                    c.sw(s3, 0);
                    c.sw(s3.wrapping_add(4), 0);
                    c.sw(s3.wrapping_add(RAIL_MOD_MODEL), model);
                    c.g[V0][0] = c.lw(r32(c, A1).wrapping_add(4));
                    let id = c.g[V0][0];
                    c.sw(s3.wrapping_add(RAIL_MOD_REF), id);
                    c.g[V1][0] = c.lw(r32(c, A1).wrapping_add(8));
                    let value = c.g[V1][0];
                    c.sw(s3.wrapping_add(0x34), value);
                    // model->obj->vt[0x160](obj).
                    c.g[A1][0] = c.lw(r32(c, A2).wrapping_add(0xc));
                    c.g[V1][0] = c.lw(r32(c, A1).wrapping_add(0xc));
                    c.g[A0][0] = c.lh(r32(c, V1).wrapping_add(0x160));
                    c.g[V0][0] = c.lw(r32(c, V1).wrapping_add(0x164));
                    let method = r32(c, V0);
                    c.g[A0][0] = sx(r32(c, A1).wrapping_add(r32(c, A0)));
                    call_ptr(c, method, 0x0035_b780)?;
                    if c.g[V0][0] == 0 {
                        rail_mod_model_box(c);
                    }
                    // Nodes, bounds; insert the entry into the hash.
                    c.cycles += 39;
                    c.g[A0][0] = c.g[S3][0];
                    RAIL_MOD_BUILD_NODES.call(c, 0x0035_b824)?;
                    c.g[A0][0] = c.g[S3][0];
                    RAIL_MOD_UPDATE_BOUNDS.call(c, 0x0035_b82c)?;
                    call_ptr(c, 0x002d_1be0, 0x0035_b834)?;
                    c.g[A1][0] = c.g[S1][0];
                    c.g[S0][0] = c.g[V0][0];
                    c.g[A0][0] = c.g[SP][0];
                    c.g[S1][0] = c.lw(r32(c, S3).wrapping_add(RAIL_MOD_ENTRY));
                    call_ptr(c, 0x0032_8f28, 0x0035_b848)?;
                    // Child of the hash root for the key at sp+0.
                    let s = sp(c);
                    c.g[V1][0] = c.lw(s.wrapping_add(4));
                    c.g[A3][0] = u64::MAX;
                    c.g[A1][0] = c.lw(s.wrapping_add(8));
                    c.g[V0][0] = sx(r32(c, S0).wrapping_add(0x50));
                    c.g[V1][0] = ((c.g[A3][0] as i64) < (c.g[V1][0] as i64)) as u64;
                    c.g[A2][0] = c.lw(s.wrapping_add(0xc));
                    if c.g[V1][0] != 0 {
                        c.g[V0][0] = c.g[S0][0];
                    }
                    c.g[A1][0] = ((c.g[A3][0] as i64) < (c.g[A1][0] as i64)) as u64;
                    c.g[A0][0] = sx(r32(c, V0).wrapping_add(0x28));
                    c.g[A3][0] = ((c.g[A3][0] as i64) < (c.g[A2][0] as i64)) as u64;
                    if c.g[A1][0] != 0 {
                        c.g[A0][0] = c.g[V0][0];
                    }
                    c.g[A2][0] = c.g[S1][0];
                    c.g[V0][0] = sx(r32(c, A0).wrapping_add(0x14));
                    c.g[A1][0] = 2;
                    if c.g[A3][0] == 0 {
                        c.g[A0][0] = c.g[V0][0];
                    }
                    c.g[A3][0] = c.g[SP][0];
                    call_ptr(c, 0x0032_8c20, 0x0035_b88c)?;
                    // s5 = the rail track (world rail table, by ref id).
                    call_ptr(c, 0x002d_1bd8, 0x0035_b894)?;
                    c.g[V1][0] = c.lw(r32(c, V0));
                    c.g[A1][0] = c.lw(r32(c, S3).wrapping_add(RAIL_MOD_REF));
                    c.g[A0][0] = c.lw(r32(c, V1).wrapping_add(8));
                    c.g[V0][0] = c.g[A1][0] & 0xff;
                    c.g[V0][0] = sx(r32(c, V0) << 2);
                    c.g[V0][0] = sx(r32(c, V0).wrapping_add(r32(c, A0)));
                    c.g[V1][0] = c.lw(r32(c, V0));
                    if c.g[V1][0] != 0 {
                        c.g[A0][0] = c.lw(r32(c, V1).wrapping_add(0x44));
                        c.cycles += 7;
                        c.g[V0][0] = sx(r32(c, A1) >> 8);
                        c.g[V0][0] = sx(r32(c, V0) << 2);
                        c.g[V0][0] = sx(r32(c, V0).wrapping_add(r32(c, A0)));
                        c.g[V1][0] = c.lw(r32(c, V0));
                        c.g[V0][0] = sx(r32(c, V1) >> 8);
                        let some = c.g[V0][0] != 0;
                        c.g[V0][0] = sx(r32(c, V0) << 2);
                        if !some {
                            c.cycles += 1;
                            c.g[V0][0] = 0;
                        }
                        c.cycles += 1;
                        c.g[S5][0] = c.g[V0][0];
                    } else {
                        c.cycles += 2;
                        c.g[S5][0] = 0;
                    }
                    // Its segments (s1), count at +0x20.
                    c.cycles += 4;
                    c.g[V0][0] = c.lw(r32(c, S5).wrapping_add(0x20));
                    c.g[S2][0] = 0;
                    c.g[S1][0] = c.lw(r32(c, S5).wrapping_add(0x24));
                    if (c.g[V0][0] as i64) <= 0 {
                        pc = 0x0035_ba58;
                        continue;
                    }
                    c.cycles += 3;
                    c.g[AT][0] = 0x3f80_0000;
                    c.mtc1(AT, 20);
                    c.g[S4][0] = u64::MAX;
                    pc = 0x0035_b900;
                }
                // Segment s1: its box -> sp; remove it from the hash node.
                0x0035_b900 => {
                    c.cycles += 44;
                    let (seg, s) = (r32(c, S1), sp(c));
                    c.lwc1(0, seg.wrapping_add(0x6c));
                    c.swc1(0, s);
                    c.lwc1(1, seg.wrapping_add(0x70));
                    c.swc1(1, s.wrapping_add(4));
                    c.lwc1(2, seg.wrapping_add(0x74));
                    c.swc1(20, s.wrapping_add(0xc));
                    c.swc1(2, s.wrapping_add(8));
                    c.lwc1(0, seg.wrapping_add(0x78));
                    c.swc1(0, s.wrapping_add(0x10));
                    c.lwc1(1, seg.wrapping_add(0x7c));
                    c.swc1(1, s.wrapping_add(0x14));
                    c.lwc1(0, seg.wrapping_add(0x80));
                    c.swc1(20, s.wrapping_add(0x1c));
                    c.swc1(0, s.wrapping_add(0x18));
                    call_ptr(c, 0x002d_1be0, 0x0035_b93c)?;
                    c.g[S0][0] = c.g[V0][0];
                    c.g[A0][0] = sx(sp(c).wrapping_add(0x20));
                    c.g[V0][0] = c.lw(r32(c, S0).wrapping_add(0xa0));
                    c.g[A1][0] = c.g[SP][0];
                    c.g[V0][0] = sx(r32(c, V0).wrapping_add(1));
                    let n = c.g[V0][0];
                    c.sw(r32(c, S0).wrapping_add(0xa0), n);
                    call_ptr(c, 0x0032_8f28, 0x0035_b958)?;
                    let s = sp(c);
                    c.g[V0][0] = c.lw(s.wrapping_add(0x24));
                    c.g[V1][0] = sx(r32(c, S0).wrapping_add(0x50));
                    c.g[A0][0] = c.lw(s.wrapping_add(0x28));
                    c.g[A1][0] = 2;
                    c.g[V0][0] = ((c.g[S4][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    c.g[T0][0] = c.lw(s.wrapping_add(0x2c));
                    if c.g[V0][0] != 0 {
                        c.g[V1][0] = c.g[S0][0];
                    }
                    c.g[A0][0] = ((c.g[S4][0] as i64) < (c.g[A0][0] as i64)) as u64;
                    c.g[V0][0] = sx(r32(c, V1).wrapping_add(0x28));
                    c.g[T0][0] = ((c.g[S4][0] as i64) < (c.g[T0][0] as i64)) as u64;
                    if c.g[A0][0] != 0 {
                        c.g[V0][0] = c.g[V1][0];
                    }
                    c.g[A2][0] = c.g[S1][0];
                    c.g[S0][0] = sx(r32(c, V0).wrapping_add(0x14));
                    c.g[A3][0] = sx(sp(c).wrapping_add(0x20));
                    if c.g[T0][0] != 0 {
                        c.g[S0][0] = c.g[V0][0];
                    }
                    c.g[A0][0] = c.lw(r32(c, S0).wrapping_add(0x10));
                    c.g[T0][0] = c.g[S0][0];
                    call_ptr(c, 0x0032_84b8, 0x0035_b9a0)?;
                    // Is the node's bucket block empty (8 words, then the
                    // 3 lists)?
                    c.g[V1][0] = c.lw(r32(c, S0).wrapping_add(0x10));
                    c.g[V0][0] = c.lw(r32(c, V1));
                    let mut used = c.g[V0][0] != 0;
                    for off in [4u32, 8, 0xc, 0x10, 0x14] {
                        if used {
                            break;
                        }
                        c.cycles += 3;
                        c.g[V0][0] = c.lw(r32(c, V1).wrapping_add(off));
                        used = c.g[V0][0] != 0;
                    }
                    if used {
                        c.g[S2][0] = sx(r32(c, S2).wrapping_add(1));
                        pc = 0x0035_ba04;
                        continue;
                    }
                    c.cycles += 3;
                    c.g[V0][0] = c.lw(r32(c, V1).wrapping_add(0x18));
                    c.g[S2][0] = sx(r32(c, S2).wrapping_add(1));
                    if c.g[V0][0] != 0 {
                        pc = 0x0035_ba04;
                        continue;
                    }
                    c.cycles += 3;
                    c.g[V0][0] = c.lw(r32(c, V1).wrapping_add(0x1c));
                    if c.g[V0][0] != 0 {
                        pc = 0x0035_ba04;
                        continue;
                    }
                    c.cycles += 3;
                    c.g[V1][0] = sx(r32(c, V1).wrapping_add(0x20));
                    c.g[A0][0] = 0;
                    pc = 0x0035_ba18;
                }
                // Not empty.
                0x0035_ba04 => {
                    c.cycles += 2;
                    c.g[V0][0] = 0;
                    pc = 0x0035_ba34;
                }
                0x0035_ba18 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw(r32(c, V1));
                    let used = c.g[V0][0] != 0;
                    c.g[A0][0] = sx(r32(c, A0).wrapping_add(1));
                    if used {
                        if back_edge_unwinds(c, 0x0035_ba04) {
                            return Ok(());
                        }
                        pc = 0x0035_ba04;
                        continue;
                    }
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[A0][0] as i64) < 3) as u64;
                    let more = c.g[V0][0] != 0;
                    c.g[V1][0] = sx(r32(c, V1).wrapping_add(4));
                    if more {
                        if back_edge_unwinds(c, 0x0035_ba18) {
                            return Ok(());
                        }
                        pc = 0x0035_ba18;
                        continue;
                    }
                    c.cycles += 1;
                    c.g[V0][0] = 1;
                    pc = 0x0035_ba34;
                }
                // Empty: free the block. Next segment.
                0x0035_ba34 => {
                    c.cycles += 2;
                    if c.g[V0][0] != 0 {
                        c.cycles += 4;
                        c.g[A0][0] = c.lw(r32(c, S0).wrapping_add(0x10));
                        call_ptr(c, 0x0031_7e50, 0x0035_ba44)?;
                        c.sw(r32(c, S0).wrapping_add(0x10), 0);
                    }
                    c.g[V0][0] = c.lw(r32(c, S5).wrapping_add(0x20));
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[S2][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    let more = c.g[V0][0] != 0;
                    c.g[S1][0] = c.lw(r32(c, S1).wrapping_add(0x64));
                    if more {
                        if back_edge_unwinds(c, 0x0035_b900) {
                            return Ok(());
                        }
                        pc = 0x0035_b900;
                        continue;
                    }
                    pc = 0x0035_ba58;
                }
                0x0035_ba58 => {
                    c.cycles += 11;
                    c.g[V0][0] = c.g[S3][0];
                    let frame = Frame { size: 0xc0 };
                    frame.restore(c, S0, 0xa0);
                    frame.restore(c, S1, 0x90);
                    frame.restore(c, S2, 0x80);
                    frame.restore(c, S3, 0x70);
                    frame.restore(c, S4, 0x60);
                    frame.restore(c, S5, 0x50);
                    frame.restore_ra(c, 0x40);
                    frame.restore_fpr(c, 20, 0xb0);
                    frame.close(c);
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x0035_b708, 0x0035_ba84);
                    return Ok(());
                }
            }
        }
    })
}

/// The model's box (`+0x60..0x74`, w = 1) into the modifier's box, grown
/// by (100, 100, 100, 0) on each side (VU0 sub/add).
pub(crate) fn rail_mod_model_box(c: &mut Cpu) {
    c.cycles += 37;
    c.g[V0][0] = c.lw(r32(c, S3).wrapping_add(RAIL_MOD_MODEL));
    let (m, s, s3) = (r32(c, V0), sp(c), r32(c, S3));
    c.g[AT][0] = 0x3f80_0000;
    c.mtc1(AT, 4);
    c.lwc1(1, m.wrapping_add(0x60));
    c.g[AT][0] = 0x42c8_0000;
    c.mtc1(AT, 3);
    c.swc1(1, s);
    c.lwc1(0, m.wrapping_add(0x64));
    c.swc1(0, s.wrapping_add(4));
    c.lwc1(1, m.wrapping_add(0x68));
    c.swc1(4, s.wrapping_add(0xc));
    c.swc1(1, s.wrapping_add(8));
    c.lwc1(2, m.wrapping_add(0x6c));
    c.lq(V1, s);
    c.swc1(2, s.wrapping_add(0x10));
    c.lwc1(0, m.wrapping_add(0x70));
    c.swc1(0, s.wrapping_add(0x14));
    c.lwc1(1, m.wrapping_add(0x74));
    c.swc1(4, s.wrapping_add(0x1c));
    c.swc1(1, s.wrapping_add(0x18));
    c.sq(V1, s.wrapping_add(0x20));
    c.lq(V0, s.wrapping_add(0x10));
    c.sq(V1, s3.wrapping_add(0x10));
    c.sq(V0, s3.wrapping_add(0x20));
    c.swc1(3, s.wrapping_add(0x28));
    c.sq(V0, s.wrapping_add(0x30));
    c.swc1(3, s.wrapping_add(0x20));
    c.swc1(3, s.wrapping_add(0x24));
    c.sw(s.wrapping_add(0x2c), 0);
    c.lqc2(3, s3.wrapping_add(0x10));
    c.lqc2(4, s.wrapping_add(0x20));
    c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
    c.sqc2(5, s3.wrapping_add(0x10));
    c.lqc2(3, s3.wrapping_add(0x20));
    c.lqc2(4, s.wrapping_add(0x20));
    c.vu0().add(0b1111, 5, 3, Src::Vec(4));
    c.sqc2(5, s3.wrapping_add(0x20));
}

pub(crate) const OC423_WORLD_OBJ_GET_BOUND_BOX: Callee = Callee {
    addr: 0x0035_0570,
    f: ee::s11::WorldObj_GetBoundBox,
};

/// `void MultiSplineModifier_InsertNodeInstances(MultiSplineModifier *self)`
/// (0x35a5f8; the reference's `setupOverlapSystem`): gets the bound box of the
/// instance (`self->+0x40 -> +0xc`) into the stack buffer and, for every node
/// `i` from 1 to `self->+4`, builds the node's box around the instance
/// position (`instance[i]->+0x40`) with `+-radius` (`self->+0x18`) in the node
/// table (`self->+0x3c`, stride 0x60: min at +0x30, max at +0x40) and inserts
/// the instance into the object interface's spatial structure
/// (`getNash()` method calls at `0x328f28` and `0x328c20`).
pub fn multi_spline_modifier_insert_node_instances(c: &mut Cpu) {
    /// Node count (`self + 4`) and the node table (`+0x3c`), node
    /// instances (`+0x44`).
    const COUNT: u32 = 4;
    const NODES: u32 = 0x3c;
    const NODE_INSTANCES: u32 = 0x44;
    /// Node table entry size.
    const NODE_SIZE: u64 = 0x60;
    guest(c, |c| {
        c.cycles += 21;
        let frame = Frame::open(c, 0xe0);
        frame.save(c, S3, 0xa0);
        c.g[A1][0] = c.g[SP][0];
        frame.save(c, S4, 0x90);
        c.g[S3][0] = c.g[A0][0];
        frame.save(c, S6, 0x70);
        c.g[A2][0] = sx((c.g[S3][0] as u32).wrapping_add(0x18));
        frame.save(c, S0, 0xd0);
        c.g[S4][0] = 1;
        frame.save(c, S1, 0xc0);
        c.g[S6][0] = sx((c.g[S3][0] as u32).wrapping_add(COUNT));
        frame.save(c, S2, 0xb0);
        frame.save(c, S5, 0x80);
        frame.save_ra(c, 0x60);
        c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x40));
        c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
        OC423_WORLD_OBJ_GET_BOUND_BOX.call(c, 0x0035_a63c)?;
        c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(COUNT));
        c.g[V0][0] = ((c.g[S4][0] as i64) < (c.g[V0][0] as i64)) as u64;
        let has_nodes = c.g[V0][0] != 0;
        c.g[S5][0] = u64::MAX;
        if has_nodes {
            c.cycles += 1;
            c.lwc1(0, (c.g[S6][0] as u32).wrapping_add(0x14));
            loop {
                c.cycles += 66;
                c.g[A2][0] = sx((c.g[S4][0] as u32) << 2);
                c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(NODE_INSTANCES));
                c.g[S0][0] = NODE_SIZE;
                // The extent vector (r, r, r, 0) on the stack at +0x20.
                c.swc1(0, frame.at(c, 0x28));
                c.mult(0, S0, S4, S0);
                c.swc1(0, frame.at(c, 0x20));
                c.g[V0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[V0][0] as u32));
                c.swc1(0, frame.at(c, 0x24));
                c.g[S4][0] = sx((c.g[S4][0] as u32).wrapping_add(1));
                c.sw(frame.at(c, 0x2c), 0);
                c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                c.g[A0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(NODES));
                // box.min = position - extent
                c.lq(2, (c.g[V1][0] as u32).wrapping_add(0x40));
                c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                c.sq(2, frame.at(c, 0x40));
                c.lqc2(3, frame.at(c, 0x40));
                c.lqc2(4, frame.at(c, 0x20));
                c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
                c.sqc2(5, frame.at(c, 0x50));
                c.lq(2, frame.at(c, 0x50));
                c.sq(2, frame.at(c, 0x30));
                c.sq(2, (c.g[A0][0] as u32).wrapping_add(0x30));
                // box.max = position + extent
                c.g[V1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(NODE_INSTANCES));
                c.g[A1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(NODES));
                c.g[V1][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[V1][0] as u32));
                c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                c.g[A1][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A1][0] as u32));
                c.lq(2, (c.g[A0][0] as u32).wrapping_add(0x40));
                c.sq(2, frame.at(c, 0x40));
                c.lqc2(3, frame.at(c, 0x40));
                c.lqc2(4, frame.at(c, 0x20));
                c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                c.sqc2(5, frame.at(c, 0x50));
                c.lq(2, frame.at(c, 0x50));
                c.sq(2, frame.at(c, 0x30));
                c.sq(2, (c.g[A1][0] as u32).wrapping_add(0x40));
                // Insert the node instance (getNash()->insert(item, &box.min)).
                c.g[V1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(NODE_INSTANCES));
                c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[V1][0] as u32));
                c.g[S2][0] = c.lw(c.g[A2][0] as u32);
                call_ptr(c, 0x002d_1be0, 0x0035_a6f0)?; // cObjectInterface_getNash
                c.g[V1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(NODES));
                c.g[S1][0] = c.g[V0][0];
                c.g[A0][0] = sx(frame.at(c, 0x30));
                c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                c.g[A1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x30));
                call_ptr(c, 0x0032_8f28, 0x0035_a708)?;
                c.g[V0][0] = c.lw(frame.at(c, 0x34));
                c.g[V1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x50));
                c.g[A1][0] = c.lw(frame.at(c, 0x38));
                c.g[A2][0] = c.g[S2][0];
                c.g[V0][0] = ((c.g[S5][0] as i64) < (c.g[V0][0] as i64)) as u64;
                c.g[T0][0] = c.lw(frame.at(c, 0x3c));
                if c.g[V0][0] != 0 {
                    c.g[V1][0] = c.g[S1][0];
                }
                c.g[A1][0] = ((c.g[S5][0] as i64) < (c.g[A1][0] as i64)) as u64;
                c.g[A0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x28));
                c.g[T0][0] = ((c.g[S5][0] as i64) < (c.g[T0][0] as i64)) as u64;
                if c.g[A1][0] != 0 {
                    c.g[A0][0] = c.g[V1][0];
                }
                c.g[A3][0] = sx(frame.at(c, 0x30));
                c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x14));
                c.g[A1][0] = 0;
                if c.g[T0][0] == 0 {
                    c.g[A0][0] = c.g[V0][0];
                }
                call_ptr(c, 0x0032_8c20, 0x0035_a748)?;
                c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(COUNT));
                c.g[V0][0] = ((c.g[S4][0] as i64) < (c.g[V0][0] as i64)) as u64;
                if c.g[V0][0] == 0 {
                    break;
                }
                c.lwc1(0, (c.g[S6][0] as u32).wrapping_add(0x14));
                if event_due(c) {
                    deliver_event_here(c, 0x0035_a650);
                }
            }
        }
        c.cycles += 10;
        frame.restore(c, S0, 0xd0);
        frame.restore(c, S1, 0xc0);
        frame.restore(c, S2, 0xb0);
        frame.restore(c, S3, 0xa0);
        frame.restore(c, S4, 0x90);
        frame.restore(c, S5, 0x80);
        frame.restore(c, S6, 0x70);
        frame.restore_ra(c, 0x60);
        frame.close(c);
        Ok(())
    })
}

/// `void RailModifier::~RailModifier(RailModifier* self, int flags)` (0x35bd70, `RailModifier_v01`): the rail modifier destructor.
/// Sets its vtable (+8 = 0x4911d0), removes the node (`self+0x44`) from the Nash spatial hash (`SpatialKey_FromAABB` of its box at +0x10, `SpatialHash_Remove` from the
/// one of the eight hashes the key signs pick, freeing the hash storage when it became empty), frees the node, re-inserts every segment box of its spline (found in
/// the world's spline table by the id at +0x30) into the hash, restores the `RailLink` vtable (+8 = 0x4912..) and unlinks (`RailModifier_ListUnlink`); with `flags & 1` frees itself.
/// Written as the dispatcher the generated body is (resume entries included).
pub fn rail_modifier_dtor(c: &mut Cpu) {
    let mut pc: u32 = c.pc;
    loop {
        match pc {
            0x0035bd70 => {
                c.cycles += 48;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xd0));
                c.g[V0][0] = 0x490000;
                c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x80));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x11d0));
                c.sq(16, (c.g[SP][0] as u32).wrapping_add(0xb0));
                c.g[S3][0] = c.g[A0][0];
                c.sq(17, (c.g[SP][0] as u32).wrapping_add(0xa0));
                c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x90));
                c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x70));
                c.g[S2][0] = c.g[A1][0];
                c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x60));
                c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x40));
                c.sd((c.g[SP][0] as u32).wrapping_add(0x30), c.g[RA][0]);
                c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0xc0));
                c.g[RA][0] = sx(0x0035bdb4);
                c.sw((c.g[S3][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                c.pc = 0x002d1be0;
                call_indirect(c, 0x002d1be0);
                if c.pc != 0x0035bdb4 {
                    return;
                }
                c.g[S0][0] = c.g[V0][0];
                c.g[S1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x44));
                c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xa0));
                c.g[A0][0] = c.g[SP][0];
                c.g[A1][0] = sx((c.g[S3][0] as u32).wrapping_add(0x10));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                c.g[RA][0] = sx(0x0035bdd4);
                c.sw((c.g[S0][0] as u32).wrapping_add(0xa0), c.g[V0][0]);
                c.pc = 0x00328f28;
                call_indirect(c, 0x00328f28);
                if c.pc != 0x0035bdd4 {
                    return;
                }
                c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
                c.g[A3][0] = 0xffffffffffffffff;
                c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x8));
                c.g[V1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x50));
                c.g[V0][0] = ((c.g[A3][0] as i64) < (c.g[V0][0] as i64)) as u64;
                c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xc));
                if c.g[V0][0] != 0 {
                    c.g[V1][0] = c.g[S0][0];
                }
                c.g[A0][0] = ((c.g[A3][0] as i64) < (c.g[A0][0] as i64)) as u64;
                c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x28));
                c.g[A3][0] = ((c.g[A3][0] as i64) < (c.g[A1][0] as i64)) as u64;
                if c.g[A0][0] != 0 {
                    c.g[V0][0] = c.g[V1][0];
                }
                c.g[A2][0] = c.g[S1][0];
                c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x14));
                c.g[A1][0] = 0x2;
                if c.g[A3][0] != 0 {
                    c.g[S0][0] = c.g[V0][0];
                }
                c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                c.g[A3][0] = c.g[SP][0];
                c.g[RA][0] = sx(0x0035be20);
                c.g[T0][0] = c.g[S0][0];
                c.pc = 0x003284b8;
                call_indirect(c, 0x003284b8);
                if c.pc != 0x0035be20 {
                    return;
                }
                c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                let t = c.g[V0][0] != 0u64;
                c.g[S6][0] = c.g[S2][0] & 0x1;
                if t {
                    pc = 0x0035be84;
                    continue;
                }
                pc = 0x0035be30;
                continue;
            }
            0x0035be30 => {
                c.cycles += 3;
                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                let t = c.g[V0][0] != 0u64;
                c.g[V0][0] = 0u64;
                if t {
                    pc = 0x0035be88;
                    continue;
                }
                pc = 0x0035be3c;
                continue;
            }
            0x0035be3c => {
                c.cycles += 3;
                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));
                let t = c.g[V0][0] != 0u64;
                c.g[V0][0] = 0u64;
                if t {
                    pc = 0x0035be88;
                    continue;
                }
                pc = 0x0035be48;
                continue;
            }
            0x0035be48 => {
                c.cycles += 3;
                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xc));
                let t = c.g[V0][0] != 0u64;
                c.g[V0][0] = 0u64;
                if t {
                    pc = 0x0035be88;
                    continue;
                }
                pc = 0x0035be54;
                continue;
            }
            0x0035be54 => {
                c.cycles += 3;
                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x10));
                let t = c.g[V0][0] != 0u64;
                c.g[V0][0] = 0u64;
                if t {
                    pc = 0x0035be88;
                    continue;
                }
                pc = 0x0035be60;
                continue;
            }
            0x0035be60 => {
                c.cycles += 3;
                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x14));
                let t = c.g[V0][0] != 0u64;
                c.g[V0][0] = 0u64;
                if t {
                    pc = 0x0035be88;
                    continue;
                }
                pc = 0x0035be6c;
                continue;
            }
            0x0035be6c => {
                c.cycles += 3;
                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x18));
                let t = c.g[V0][0] != 0u64;
                c.g[V0][0] = 0u64;
                if t {
                    pc = 0x0035be88;
                    continue;
                }
                pc = 0x0035be78;
                continue;
            }
            0x0035be78 => {
                c.cycles += 3;
                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x1c));
                let t = c.g[V0][0] == 0u64;
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                if t {
                    pc = 0x0035be98;
                    continue;
                }
                pc = 0x0035be84;
                continue;
            }
            0x0035be84 => {
                c.cycles += 1;
                c.g[V0][0] = 0u64;
                pc = 0x0035be88;
                continue;
            }
            0x0035be88 => {
                c.cycles += 2;
                let t = true;
                c.g[S7][0] = 0x490000;
                if t {
                    pc = 0x0035bebc;
                    continue;
                }
                pc = 0x0035be90;
                continue;
            }
            0x0035be90 => {
                c.cycles += 2;
                let t = true;
                c.g[V0][0] = 0u64;
                if t {
                    pc = 0x0035bebc;
                    continue;
                }
                pc = 0x0035be98;
                continue;
            }
            0x0035be98 => {
                c.cycles += 2;
                c.g[A0][0] = 0u64;
                c.g[S7][0] = 0x490000;
                pc = 0x0035bea0;
                continue;
            }
            0x0035bea0 => {
                c.cycles += 3;
                c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                let t = c.g[V0][0] != 0u64;
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                if t {
                    if c.cycles >= c.next_event {
                        c.pc = 0x0035be90;
                        if c.event() {
                            return;
                        }
                    }
                    pc = 0x0035be90;
                    continue;
                }
                pc = 0x0035beac;
                continue;
            }
            0x0035beac => {
                c.cycles += 3;
                c.g[V0][0] = ((c.g[A0][0] as i64) < 3i64) as u64;
                let t = c.g[V0][0] != 0u64;
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x4));
                if t {
                    if c.cycles >= c.next_event {
                        c.pc = 0x0035bea0;
                        if c.event() {
                            return;
                        }
                    }
                    pc = 0x0035bea0;
                    continue;
                }
                pc = 0x0035beb8;
                continue;
            }
            0x0035beb8 => {
                c.cycles += 1;
                c.g[V0][0] = 0x1;
                pc = 0x0035bebc;
                continue;
            }
            0x0035bebc => {
                c.cycles += 2;
                let t = c.g[V0][0] == 0u64;

                if t {
                    pc = 0x0035bed0;
                    continue;
                }
                pc = 0x0035bec4;
                continue;
            }
            0x0035bec4 => {
                c.cycles += 3;
                c.g[RA][0] = sx(0x0035becc);
                c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                c.pc = 0x00317e50;
                call_indirect(c, 0x00317e50);
                if c.pc != 0x0035becc {
                    return;
                }
                c.sw((c.g[S0][0] as u32).wrapping_add(0x10), 0u64);
                pc = 0x0035bed0;
                continue;
            }
            0x0035bed0 => {
                c.cycles += 13;
                c.g[RA][0] = sx(0x0035bed8);
                c.g[A0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x44));
                c.pc = 0x00317e50;
                call_indirect(c, 0x00317e50);
                if c.pc != 0x0035bed8 {
                    return;
                }
                c.g[RA][0] = sx(0x0035bee0);
                c.pc = 0x002d1bd8;
                call_indirect(c, 0x002d1bd8);
                if c.pc != 0x0035bee0 {
                    return;
                }
                c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                c.g[A1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x30));
                c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));
                c.g[V0][0] = c.g[A1][0] & 0xff;
                c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                c.g[V1][0] = c.lw(c.g[V0][0] as u32);

                if c.g[V1][0] != 0u64 {
                    c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x44));
                    pc = 0x0035bf0c;
                    continue;
                }
                pc = 0x0035bf04;
                continue;
            }
            0x0035bf04 => {
                c.cycles += 2;
                let t = true;
                c.g[S5][0] = 0u64;
                if t {
                    pc = 0x0035bf30;
                    continue;
                }
                pc = 0x0035bf0c;
                continue;
            }
            0x0035bf0c => {
                c.cycles += 7;
                c.g[V0][0] = sx((c.g[A1][0] as u32) >> 8);
                c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                c.g[V0][0] = sx((c.g[V1][0] as u32) >> 8);
                let t = c.g[V0][0] != 0u64;
                c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                if t {
                    pc = 0x0035bf2c;
                    continue;
                }
                pc = 0x0035bf28;
                continue;
            }
            0x0035bf28 => {
                c.cycles += 1;
                c.g[V0][0] = 0u64;
                pc = 0x0035bf2c;
                continue;
            }
            0x0035bf2c => {
                c.cycles += 1;
                c.g[S5][0] = c.g[V0][0];
                pc = 0x0035bf30;
                continue;
            }
            0x0035bf30 => {
                c.cycles += 4;
                c.g[V0][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x20));
                c.g[S2][0] = 0u64;
                let t = (c.g[V0][0] as i64) <= 0;
                c.g[S1][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x24));
                if t {
                    pc = 0x0035bff0;
                    continue;
                }
                pc = 0x0035bf40;
                continue;
            }
            0x0035bf40 => {
                c.cycles += 4;
                c.g[AT][0] = 0x3f800000;
                c.mtc1(1, 20);
                c.g[S4][0] = 0xffffffffffffffff;
                pc = 0x0035bf50;
                continue;
            }
            0x0035bf50 => {
                c.cycles += 40;
                c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x6c));
                c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x10));
                c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x70));
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x14));
                c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x74));
                c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x1c));
                c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x18));
                c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x78));
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x20));
                c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x7c));
                c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x24));
                c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x80));
                c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x2c));
                c.g[RA][0] = sx(0x0035bf90);
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x28));
                c.pc = 0x002d1be0;
                call_indirect(c, 0x002d1be0);
                if c.pc != 0x0035bf90 {
                    return;
                }
                c.g[S0][0] = c.g[V0][0];
                c.g[A0][0] = c.g[SP][0];
                c.g[RA][0] = sx(0x0035bfa0);
                c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                c.pc = 0x00328f28;
                call_indirect(c, 0x00328f28);
                if c.pc != 0x0035bfa0 {
                    return;
                }
                c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
                c.g[V1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x50));
                c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x8));
                c.g[A2][0] = c.g[S1][0];
                c.g[V0][0] = ((c.g[S4][0] as i64) < (c.g[V0][0] as i64)) as u64;
                c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xc));
                if c.g[V0][0] != 0 {
                    c.g[V1][0] = c.g[S0][0];
                }
                c.g[A1][0] = ((c.g[S4][0] as i64) < (c.g[A1][0] as i64)) as u64;
                c.g[A0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x28));
                c.g[T0][0] = ((c.g[S4][0] as i64) < (c.g[T0][0] as i64)) as u64;
                if c.g[A1][0] != 0 {
                    c.g[A0][0] = c.g[V1][0];
                }
                c.g[A3][0] = c.g[SP][0];
                c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x14));
                c.g[A1][0] = 0x2;
                c.g[RA][0] = sx(0x0035bfe0);
                if c.g[T0][0] == 0 {
                    c.g[A0][0] = c.g[V0][0];
                }
                c.pc = 0x00328c20;
                call_indirect(c, 0x00328c20);
                if c.pc != 0x0035bfe0 {
                    return;
                }
                c.g[V0][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x20));
                c.g[V0][0] = ((c.g[S2][0] as i64) < (c.g[V0][0] as i64)) as u64;
                let t = c.g[V0][0] != 0u64;
                c.g[S1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x64));
                if t {
                    if c.cycles >= c.next_event {
                        c.pc = 0x0035bf50;
                        if c.event() {
                            return;
                        }
                    }
                    pc = 0x0035bf50;
                    continue;
                }
                pc = 0x0035bff0;
                continue;
            }
            0x0035bff0 => {
                c.cycles += 6;
                c.g[V0][0] = sx((c.g[S7][0] as u32).wrapping_add(0x1200));
                c.g[A0][0] = c.g[S3][0];
                c.g[RA][0] = sx(0x0035c000);
                c.sw((c.g[S3][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                c.pc = 0x0035b6d0;
                call_indirect(c, 0x0035b6d0);
                if c.pc != 0x0035c000 {
                    return;
                }
                let t = c.g[S6][0] == 0u64;
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xb0));
                if t {
                    pc = 0x0035c014;
                    continue;
                }
                pc = 0x0035c008;
                continue;
            }
            0x0035c008 => {
                c.cycles += 3;
                c.g[RA][0] = sx(0x0035c010);
                c.g[A0][0] = c.g[S3][0];
                c.pc = 0x00317e50;
                call_indirect(c, 0x00317e50);
                if c.pc != 0x0035c010 {
                    return;
                }
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xb0));
                pc = 0x0035c014;
                continue;
            }
            0x0035c014 => {
                c.cycles += 11;
                c.lq(17, (c.g[SP][0] as u32).wrapping_add(0xa0));
                c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x90));
                c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x80));
                c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x70));
                c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x60));
                c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x40));
                c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x30));
                c.lwc1(20, (c.g[SP][0] as u32).wrapping_add(0xc0));
                let t = c.g[RA][0] as u32;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xd0));
                c.pc = t;
                return;
            }
            _ => {
                c.jump_out(pc, 0x0035bd70, 0x0035c040);
                return;
            }
        }
    }
}

/// `cMultiSplineModifier::cMultiSplineModifier(cBxReplayFrame *)` (0x35a118,
/// `MultiSplineModifier_ctor_2`): builds a multi-spline from a replay frame.
/// Sets the vtable and the defaults (spline id -1, no segment), reads the
/// model count and spline header through the stream's vtable (slots 0x10,
/// 0x18), loads the spline path, allocates the node arrays, then takes one
/// instance id per model from the stream, allocates its instance, and clones,
/// inserts and flags the root transform dirty. Returns `this`.
pub fn multispline_modifier_ctor_2(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 41;
        let frame = Frame::open(c, 0x70);
        frame.save(c, S0, 0x60);
        c.g[V0][0] = sx(0x0049_0000u32.wrapping_sub(0xe98));
        frame.save(c, S2, 0x40);
        c.g[S0][0] = u64::MAX; // 0xffff_ffff_ffff_0000 | 0xffff
        frame.save(c, S1, 0x50);
        c.g[S2][0] = c.g[A0][0];
        frame.save(c, S3, 0x30);
        frame.save(c, S4, 0x20);
        c.g[A2][0] = 0x34;
        frame.save_ra(c, 0x10);
        c.g[S4][0] = c.g[A1][0];

        // Defaults: vtable, spline id -1, no segment, zero length.
        let this = c.g[S2][0] as u32;
        let vtbl = c.g[V0][0];
        Addr(this).sw(c, vtbl);
        c.g[A1][0] = sx(this.wrapping_add(4));
        let id = c.g[S0][0];
        Addr(this.wrapping_add(0x48)).sw(c, id);
        c.g[S1][0] = sx(this.wrapping_add(0x48));
        Addr(this.wrapping_add(0x50)).sw(c, 0);
        c.g[S3][0] = 0;
        Addr(this.wrapping_add(0x4c)).sw(c, 0);
        Addr(this.wrapping_add(0x54)).sw(c, 0);

        // stream->read(&NumModels, 52): slot 0x10 of the stream's vtable.
        let stream = c.g[S4][0] as u32;
        c.g[V0][0] = Addr(stream).lw(c);
        let vt = c.g[V0][0] as u32;
        c.g[A0][0] = Addr(vt.wrapping_add(0x10)).lh(c);
        c.g[V1][0] = Addr(vt.wrapping_add(0x14)).lw(c);
        let target = c.g[V1][0] as u32;
        c.g[A0][0] = sx(stream.wrapping_add(c.g[A0][0] as u32));
        call_ptr(c, target, 0x0035_a184)?;

        // cSpline_readFromReplayFrame(&this->Spline, stream).
        c.g[A0][0] = c.g[S1][0];
        c.g[A1][0] = c.g[S4][0];
        Callee {
            addr: 0x0034_5570,
            f: ee::s11::f_00345570,
        }
        .call(c, 0x0035_a190)?;

        // stream->readReplayInstance(): slot 0x18 of the stream's vtable.
        let stream = c.g[S4][0] as u32;
        c.g[V1][0] = Addr(stream).lw(c);
        let vt = c.g[V1][0] as u32;
        c.g[A0][0] = Addr(vt.wrapping_add(0x18)).lh(c);
        c.g[V0][0] = Addr(vt.wrapping_add(0x1c)).lw(c);
        let target = c.g[V0][0] as u32;
        c.g[A0][0] = sx(stream.wrapping_add(c.g[A0][0] as u32));
        call_ptr(c, target, 0x0035_a1a4)?;
        let instance = c.g[V0][0];
        let this = c.g[S2][0] as u32;
        Addr(this.wrapping_add(0x40)).sw(c, instance);

        // cMultiSplineModifier_allocNodes(this).
        c.g[A0][0] = c.g[S2][0];
        Callee {
            addr: 0x0035_a328,
            f: ee::s11::f_0035a328,
        }
        .call(c, 0x0035_a1b0)?;

        // for (i = 0; i < NumModels; i++) NodeInst[i] = allocInstance(man, id).
        c.g[V0][0] = Addr(c.g[S2][0] as u32).off(4).lw(c);
        let no_models = (c.g[V0][0] as i64) <= 0;
        let id = c.g[S0][0];
        Addr(frame.at(c, 0)).sw(c, id);
        if !no_models {
            c.cycles += 1;
            c.g[V1][0] = Addr(c.g[S4][0] as u32).lw(c);
            loop {
                c.cycles += 20;
                c.g[A1][0] = c.g[SP][0];
                c.g[A2][0] = 4;
                let v1 = c.g[V1][0] as u32;
                c.g[A0][0] = Addr(v1.wrapping_add(0x10)).lh(c);
                c.g[V0][0] = Addr(v1.wrapping_add(0x14)).lw(c);
                let target = c.g[V0][0] as u32;
                c.g[A0][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[A0][0] as u32));
                call_ptr(c, target, 0x0035_a1d8)?;
                // cObjectInterface_getInstanceMan().
                call_ptr(c, 0x002d_1ce0, 0x0035_a1e0)?;
                c.g[A1][0] = Addr(sp(c)).lw(c);
                c.g[A0][0] = c.g[V0][0];
                Callee {
                    addr: 0x0035_11d0,
                    f: ee::s11::f_003511d0,
                }
                .call(c, 0x0035_a1ec)?;
                let this = c.g[S2][0] as u32;
                c.g[A0][0] = Addr(this.wrapping_add(0x44)).lw(c);
                let s3 = c.g[S3][0] as u32;
                c.g[V1][0] = sx(s3 << 2);
                c.g[S3][0] = sx(s3.wrapping_add(1));
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                let slot = c.g[V1][0] as u32;
                let inst = c.g[V0][0];
                Addr(slot).sw(c, inst);
                c.g[V0][0] = Addr(this.wrapping_add(4)).lw(c);
                c.g[V0][0] = ((c.g[S3][0] as i64) < (c.g[V0][0] as i64)) as u64;
                if c.g[V0][0] == 0 {
                    break;
                }
                c.g[V1][0] = Addr(c.g[S4][0] as u32).lw(c);
                if event_due(c) {
                    deliver_event_here(c, 0x0035_a1c0);
                }
            }
        }

        // cMultiSplineModifier_CloneInstances(this); setupOverlapSystem(this).
        c.cycles += 15;
        c.g[A0][0] = c.g[S2][0];
        Callee {
            addr: 0x0035_a458,
            f: ee::s11::f_0035a458,
        }
        .call(c, 0x0035_a218)?;
        c.g[A0][0] = c.g[S2][0];
        Callee {
            addr: 0x0035_a5f8,
            f: ee::s11::f_0035a5f8,
        }
        .call(c, 0x0035_a220)?;

        // RootTransformDirty = 1; return this.
        c.g[V1][0] = 1;
        c.g[V0][0] = c.g[S2][0];
        let this = c.g[S2][0] as u32;
        Addr(this.wrapping_add(0x30)).sw(c, 1);
        frame.restore(c, S0, 0x60);
        frame.restore(c, S1, 0x50);
        frame.restore(c, S2, 0x40);
        frame.restore(c, S3, 0x30);
        frame.restore(c, S4, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

/// `MultiSplineModifier_RemoveNodeInstances` (0x0035a780): the normal entry, converted from the generated body
/// (a `match pc` / labelled-block body: every register, cycle and call kept).
/// Any other `pc` (a resume after an unwound callee or event) runs the
/// generated body (at install: its `__generated` alias).
pub fn multi_spline_modifier_remove_node_instances(c: &mut Cpu) {
    if c.pc != 0x0035a780 {
        return multi_spline_modifier_remove_node_instances_resume(c);
    }
    guest(c, |c| {
        let mut pc: u32 = 0x0035a780;
        loop {
            match pc {
                0x0035a780 => {
                    c.cycles += 13;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x70));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.g[S2][0] = 0x1;
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.g[S3][0] = c.g[A0][0];
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x10), c.g[RA][0]);
                    c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = ((c.g[S2][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[S4][0] = 0xffffffffffffffff;
                    if t {
                        pc = 0x0035a8f4;
                        continue;
                    }
                    pc = 0x0035a7b4;
                    continue;
                }
                0x0035a7b4 => {
                    c.cycles += 1;
                    c.g[V1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x44));
                    pc = 0x0035a7b8;
                    continue;
                }
                0x0035a7b8 => {
                    c.cycles += 37;
                    c.g[V0][0] = sx((c.g[S2][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[RA][0] = sx(0x0035a7c8);
                    c.g[S1][0] = c.lw(c.g[V0][0] as u32);
                    call_ptr(c, 0x002d1be0, 0x0035a7c8)?;
                    c.g[A1][0] = 0x60;
                    c.g[S0][0] = c.g[V0][0];
                    c.mult(0, 5, 18, 5);
                    c.g[V1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x3c));
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xa0));
                    c.g[A0][0] = c.g[SP][0];
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.sw((c.g[S0][0] as u32).wrapping_add(0xa0), c.g[V0][0]);
                    c.g[RA][0] = sx(0x0035a7f4);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x30));
                    call_ptr(c, 0x00328f28, 0x0035a7f4)?;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
                    c.g[V1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x50));
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x8));
                    c.g[A2][0] = c.g[S1][0];
                    c.g[V0][0] = ((c.g[S4][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xc));
                    if c.g[V0][0] != 0 {
                        c.g[V1][0] = c.g[S0][0];
                    }
                    c.g[A0][0] = ((c.g[S4][0] as i64) < (c.g[A0][0] as i64)) as u64;
                    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x28));
                    c.g[T0][0] = ((c.g[S4][0] as i64) < (c.g[T0][0] as i64)) as u64;
                    if c.g[A0][0] != 0 {
                        c.g[V0][0] = c.g[V1][0];
                    }
                    c.g[A1][0] = 0u64;
                    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x14));
                    c.g[A3][0] = c.g[SP][0];
                    if c.g[T0][0] != 0 {
                        c.g[S0][0] = c.g[V0][0];
                    }
                    c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    c.g[RA][0] = sx(0x0035a83c);
                    c.g[T0][0] = c.g[S0][0];
                    call_ptr(c, 0x003284b8, 0x0035a83c)?;
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);

                    if c.g[V0][0] != 0u64 {
                        c.g[S1][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                        pc = 0x0035a8a0;
                        continue;
                    }
                    pc = 0x0035a84c;
                    continue;
                }
                0x0035a84c => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));

                    if c.g[V0][0] != 0u64 {
                        c.g[S1][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                        pc = 0x0035a8a0;
                        continue;
                    }
                    pc = 0x0035a858;
                    continue;
                }
                0x0035a858 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));

                    if c.g[V0][0] != 0u64 {
                        c.g[S1][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                        pc = 0x0035a8a0;
                        continue;
                    }
                    pc = 0x0035a864;
                    continue;
                }
                0x0035a864 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xc));

                    if c.g[V0][0] != 0u64 {
                        c.g[S1][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                        pc = 0x0035a8a0;
                        continue;
                    }
                    pc = 0x0035a870;
                    continue;
                }
                0x0035a870 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x10));
                    let t = c.g[V0][0] != 0u64;
                    c.g[S1][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                    if t {
                        pc = 0x0035a8a0;
                        continue;
                    }
                    pc = 0x0035a87c;
                    continue;
                }
                0x0035a87c => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x14));
                    let t = c.g[V0][0] != 0u64;

                    if t {
                        pc = 0x0035a8a0;
                        continue;
                    }
                    pc = 0x0035a888;
                    continue;
                }
                0x0035a888 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x18));
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x0035a8cc;
                        continue;
                    }
                    pc = 0x0035a894;
                    continue;
                }
                0x0035a894 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x1c));

                    if c.g[V0][0] == 0u64 {
                        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                        pc = 0x0035a8a8;
                        continue;
                    }
                    pc = 0x0035a8a0;
                    continue;
                }
                0x0035a8a0 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x0035a8cc;
                        continue;
                    }
                    pc = 0x0035a8a8;
                    continue;
                }
                0x0035a8a8 => {
                    c.cycles += 2;
                    c.g[A0][0] = 0u64;
                    pc = 0x0035a8b0;
                    continue;
                }
                0x0035a8b0 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[V0][0] != 0u64;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                    if t {
                        if back_edge_unwinds(c, 0x0035a8a0) {
                            return Ok(());
                        }
                        pc = 0x0035a8a0;
                        continue;
                    }
                    pc = 0x0035a8bc;
                    continue;
                }
                0x0035a8bc => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[A0][0] as i64) < 3i64) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x4));
                    if t {
                        if back_edge_unwinds(c, 0x0035a8b0) {
                            return Ok(());
                        }
                        pc = 0x0035a8b0;
                        continue;
                    }
                    pc = 0x0035a8c8;
                    continue;
                }
                0x0035a8c8 => {
                    c.cycles += 1;
                    c.g[V0][0] = 0x1;
                    pc = 0x0035a8cc;
                    continue;
                }
                0x0035a8cc => {
                    c.cycles += 2;

                    if c.g[V0][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x4));
                        pc = 0x0035a8e4;
                        continue;
                    }
                    pc = 0x0035a8d4;
                    continue;
                }
                0x0035a8d4 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0035a8dc);
                    c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    call_ptr(c, 0x00317e50, 0x0035a8dc)?;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x10), 0u64);
                    c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x4));
                    pc = 0x0035a8e4;
                    continue;
                }
                0x0035a8e4 => {
                    c.cycles += 4;
                    c.g[S2][0] = c.g[S1][0];
                    c.g[V0][0] = ((c.g[S2][0] as i64) < (c.g[V0][0] as i64)) as u64;

                    if c.g[V0][0] != 0u64 {
                        c.g[V1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x44));
                        if back_edge_unwinds(c, 0x0035a7b8) {
                            return Ok(());
                        }
                        pc = 0x0035a7b8;
                        continue;
                    }
                    pc = 0x0035a8f4;
                    continue;
                }
                0x0035a8f4 => {
                    c.cycles += 8;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x60));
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
                    c.jump_out(pc, 0x0035a780, 0x0035a914);
                    return Ok(());
                }
            }
        }
    });
}

/// Native resume of `multi_spline_modifier_remove_node_instances` (converted from the `generated` body): any entry
/// other than 0x0035a780, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn multi_spline_modifier_remove_node_instances_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x0035a780 => {
                    c.cycles += 13;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x70));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.g[S2][0] = 0x1;
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.g[S3][0] = c.g[A0][0];
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x10), c.g[RA][0]);
                    c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = ((c.g[S2][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[S4][0] = 0xffffffffffffffff;
                    if t {
                        pc = 0x0035a8f4;
                        continue;
                    }
                    pc = 0x0035a7b4;
                    continue;
                }
                0x0035a7b4 => {
                    c.cycles += 1;
                    c.g[V1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x44));
                    pc = 0x0035a7b8;
                    continue;
                }
                0x0035a7b8 => {
                    c.cycles += 37;
                    c.g[V0][0] = sx((c.g[S2][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[RA][0] = sx(0x0035a7c8);
                    c.g[S1][0] = c.lw(c.g[V0][0] as u32);
                    call_ptr(c, 0x002d1be0, 0x0035a7c8)?;
                    c.g[A1][0] = 0x60;
                    c.g[S0][0] = c.g[V0][0];
                    c.mult(0, 5, 18, 5);
                    c.g[V1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x3c));
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xa0));
                    c.g[A0][0] = c.g[SP][0];
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.sw((c.g[S0][0] as u32).wrapping_add(0xa0), c.g[V0][0]);
                    c.g[RA][0] = sx(0x0035a7f4);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x30));
                    call_ptr(c, 0x00328f28, 0x0035a7f4)?;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
                    c.g[V1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x50));
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x8));
                    c.g[A2][0] = c.g[S1][0];
                    c.g[V0][0] = ((c.g[S4][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xc));
                    if c.g[V0][0] != 0 {
                        c.g[V1][0] = c.g[S0][0];
                    }
                    c.g[A0][0] = ((c.g[S4][0] as i64) < (c.g[A0][0] as i64)) as u64;
                    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x28));
                    c.g[T0][0] = ((c.g[S4][0] as i64) < (c.g[T0][0] as i64)) as u64;
                    if c.g[A0][0] != 0 {
                        c.g[V0][0] = c.g[V1][0];
                    }
                    c.g[A1][0] = 0u64;
                    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x14));
                    c.g[A3][0] = c.g[SP][0];
                    if c.g[T0][0] != 0 {
                        c.g[S0][0] = c.g[V0][0];
                    }
                    c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    c.g[RA][0] = sx(0x0035a83c);
                    c.g[T0][0] = c.g[S0][0];
                    call_ptr(c, 0x003284b8, 0x0035a83c)?;
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);

                    if c.g[V0][0] != 0u64 {
                        c.g[S1][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                        pc = 0x0035a8a0;
                        continue;
                    }
                    pc = 0x0035a84c;
                    continue;
                }
                0x0035a84c => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));

                    if c.g[V0][0] != 0u64 {
                        c.g[S1][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                        pc = 0x0035a8a0;
                        continue;
                    }
                    pc = 0x0035a858;
                    continue;
                }
                0x0035a858 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));

                    if c.g[V0][0] != 0u64 {
                        c.g[S1][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                        pc = 0x0035a8a0;
                        continue;
                    }
                    pc = 0x0035a864;
                    continue;
                }
                0x0035a864 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xc));

                    if c.g[V0][0] != 0u64 {
                        c.g[S1][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                        pc = 0x0035a8a0;
                        continue;
                    }
                    pc = 0x0035a870;
                    continue;
                }
                0x0035a870 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x10));
                    let t = c.g[V0][0] != 0u64;
                    c.g[S1][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                    if t {
                        pc = 0x0035a8a0;
                        continue;
                    }
                    pc = 0x0035a87c;
                    continue;
                }
                0x0035a87c => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x14));
                    let t = c.g[V0][0] != 0u64;

                    if t {
                        pc = 0x0035a8a0;
                        continue;
                    }
                    pc = 0x0035a888;
                    continue;
                }
                0x0035a888 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x18));
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x0035a8cc;
                        continue;
                    }
                    pc = 0x0035a894;
                    continue;
                }
                0x0035a894 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x1c));

                    if c.g[V0][0] == 0u64 {
                        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                        pc = 0x0035a8a8;
                        continue;
                    }
                    pc = 0x0035a8a0;
                    continue;
                }
                0x0035a8a0 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x0035a8cc;
                        continue;
                    }
                    pc = 0x0035a8a8;
                    continue;
                }
                0x0035a8a8 => {
                    c.cycles += 2;
                    c.g[A0][0] = 0u64;
                    pc = 0x0035a8b0;
                    continue;
                }
                0x0035a8b0 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[V0][0] != 0u64;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                    if t {
                        if back_edge_unwinds(c, 0x0035a8a0) {
                            return Ok(());
                        }
                        pc = 0x0035a8a0;
                        continue;
                    }
                    pc = 0x0035a8bc;
                    continue;
                }
                0x0035a8bc => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[A0][0] as i64) < 3i64) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x4));
                    if t {
                        if back_edge_unwinds(c, 0x0035a8b0) {
                            return Ok(());
                        }
                        pc = 0x0035a8b0;
                        continue;
                    }
                    pc = 0x0035a8c8;
                    continue;
                }
                0x0035a8c8 => {
                    c.cycles += 1;
                    c.g[V0][0] = 0x1;
                    pc = 0x0035a8cc;
                    continue;
                }
                0x0035a8cc => {
                    c.cycles += 2;

                    if c.g[V0][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x4));
                        pc = 0x0035a8e4;
                        continue;
                    }
                    pc = 0x0035a8d4;
                    continue;
                }
                0x0035a8d4 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0035a8dc);
                    c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    call_ptr(c, 0x00317e50, 0x0035a8dc)?;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x10), 0u64);
                    c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x4));
                    pc = 0x0035a8e4;
                    continue;
                }
                0x0035a8e4 => {
                    c.cycles += 4;
                    c.g[S2][0] = c.g[S1][0];
                    c.g[V0][0] = ((c.g[S2][0] as i64) < (c.g[V0][0] as i64)) as u64;

                    if c.g[V0][0] != 0u64 {
                        c.g[V1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x44));
                        if back_edge_unwinds(c, 0x0035a7b8) {
                            return Ok(());
                        }
                        pc = 0x0035a7b8;
                        continue;
                    }
                    pc = 0x0035a8f4;
                    continue;
                }
                0x0035a8f4 => {
                    c.cycles += 8;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x60));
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
                    c.jump_out(pc, 0x0035a780, 0x0035a914);
                    return Ok(());
                }
            }
        }
    });
}

/// `RailModifier* RailModifier::RailModifier(self, Stream* s)` (0x35ba88): the
/// stream constructor: vtable, two reads (the 0x30-byte bound box and the
/// instance), `BuildRailNodes`, the nash insert of the whole box, then the
/// removal of every segment box of the instance's track from the spatial hash,
/// with the track found through the instance handle (`World_GetInstance`).
/// The resumable pc-dispatcher body converted from the generated text: the
/// normal entry only, any other `pc` (a resume after an unwound callee or a
/// delivered event) runs the generated body. Returns `self`.
pub fn rail_modifier_ctor_2(c: &mut Cpu) {
    if c.pc != 0x0035ba88 {
        // INSTALL: switch to `ee::s11::f_0035ba88__generated` once the function
        // is in overrides.txt (the plain name goes through the override slot).
        return rail_modifier_ctor_2_resume(c);
    }
    guest(c, |c| -> Flow {
        let mut pc: u32 = 0x0035ba88;
        loop {
            match pc {
                0x0035ba88 => {
                    c.cycles += 70;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xb0));
                    c.g[V1][0] = 0xffffffffffff0000;
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.g[V0][0] = 0x490000;
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x90));
                    c.g[S3][0] = c.g[A0][0];
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x11d0));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.g[V1][0] = c.g[V1][0] | 0xffff;
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.g[S0][0] = c.g[A1][0];
                    c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.g[S1][0] = sx((c.g[S3][0] as u32).wrapping_add(0x10));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x30), c.g[RA][0]);
                    c.g[A2][0] = 0x30;
                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0xa0));
                    c.g[A1][0] = c.g[S1][0];
                    c.sw((c.g[S3][0] as u32).wrapping_add(0x30), c.g[V1][0]);
                    c.sw((c.g[S3][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    c.sw(c.g[S3][0] as u32, 0u64);
                    c.sw((c.g[S3][0] as u32).wrapping_add(0x4), 0u64);
                    c.g[V0][0] = c.lw(c.g[S0][0] as u32);
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x10));
                    c.g[A3][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x14));
                    let t = c.g[A3][0] as u32;
                    c.g[RA][0] = sx(0x0035baf4);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x0035baf4)?;
                    c.g[V1][0] = c.lw(c.g[S0][0] as u32);
                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x18));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x1c));
                    let t = c.g[V0][0] as u32;
                    c.g[RA][0] = sx(0x0035bb08);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x0035bb08)?;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[RA][0] = sx(0x0035bb14);
                    c.sw((c.g[S3][0] as u32).wrapping_add(0x40), c.g[V0][0]);
                    Callee {
                        addr: 0x0035c0e8,
                        f: ee::s11::RailModifier_BuildRailNodes,
                    }
                    .call(c, 0x0035bb14)?;
                    c.g[RA][0] = sx(0x0035bb1c);
                    call_ptr(c, 0x002d1be0, 0x0035bb1c)?;
                    c.g[A1][0] = c.g[S1][0];
                    c.g[S0][0] = c.g[V0][0];
                    c.g[A0][0] = c.g[SP][0];
                    c.g[RA][0] = sx(0x0035bb30);
                    c.g[S1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x44));
                    call_ptr(c, 0x00328f28, 0x0035bb30)?;
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
                    c.g[A3][0] = 0xffffffffffffffff;
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x50));
                    c.g[V1][0] = ((c.g[A3][0] as i64) < (c.g[V1][0] as i64)) as u64;
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xc));
                    if c.g[V1][0] != 0 {
                        c.g[V0][0] = c.g[S0][0];
                    }
                    c.g[A1][0] = ((c.g[A3][0] as i64) < (c.g[A1][0] as i64)) as u64;
                    c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x28));
                    c.g[A3][0] = ((c.g[A3][0] as i64) < (c.g[A2][0] as i64)) as u64;
                    if c.g[A1][0] != 0 {
                        c.g[A0][0] = c.g[V0][0];
                    }
                    c.g[A2][0] = c.g[S1][0];
                    c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x14));
                    c.g[A1][0] = 0x2;
                    if c.g[A3][0] == 0 {
                        c.g[A0][0] = c.g[V0][0];
                    }
                    c.g[RA][0] = sx(0x0035bb74);
                    c.g[A3][0] = c.g[SP][0];
                    call_ptr(c, 0x00328c20, 0x0035bb74)?;
                    c.g[RA][0] = sx(0x0035bb7c);
                    call_ptr(c, 0x002d1bd8, 0x0035bb7c)?;
                    c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                    c.g[A1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x30));
                    c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = c.g[A1][0] & 0xff;
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                    if c.g[V1][0] != 0u64 {
                        c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x44));
                        pc = 0x0035bba8;
                        continue;
                    }
                    pc = 0x0035bba0;
                    continue;
                }
                0x0035bba0 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[S5][0] = 0u64;
                    if t {
                        pc = 0x0035bbcc;
                        continue;
                    }
                    pc = 0x0035bba8;
                    continue;
                }
                0x0035bba8 => {
                    c.cycles += 7;
                    c.g[V0][0] = sx((c.g[A1][0] as u32) >> 8);
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                    c.g[V0][0] = sx((c.g[V1][0] as u32) >> 8);
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    if t {
                        pc = 0x0035bbc8;
                        continue;
                    }
                    pc = 0x0035bbc4;
                    continue;
                }
                0x0035bbc4 => {
                    c.cycles += 1;
                    c.g[V0][0] = 0u64;
                    pc = 0x0035bbc8;
                    continue;
                }
                0x0035bbc8 => {
                    c.cycles += 1;
                    c.g[S5][0] = c.g[V0][0];
                    pc = 0x0035bbcc;
                    continue;
                }
                0x0035bbcc => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x20));
                    c.g[S2][0] = 0u64;
                    let t = (c.g[V0][0] as i64) <= 0;
                    c.g[S1][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x24));
                    if t {
                        pc = 0x0035bd40;
                        continue;
                    }
                    pc = 0x0035bbdc;
                    continue;
                }
                0x0035bbdc => {
                    c.cycles += 3;
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 20);
                    c.g[S4][0] = 0xffffffffffffffff;
                    pc = 0x0035bbe8;
                    continue;
                }
                0x0035bbe8 => {
                    c.cycles += 44;
                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x6c));
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x70));
                    c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x14));
                    c.lwc1(2, (c.g[S1][0] as u32).wrapping_add(0x74));
                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x1c));
                    c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x18));
                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x78));
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x7c));
                    c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x24));
                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x80));
                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x2c));
                    c.g[RA][0] = sx(0x0035bc24);
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x28));
                    call_ptr(c, 0x002d1be0, 0x0035bc24)?;
                    c.g[S0][0] = c.g[V0][0];
                    c.g[A0][0] = c.g[SP][0];
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xa0));
                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                    c.g[RA][0] = sx(0x0035bc40);
                    c.sw((c.g[S0][0] as u32).wrapping_add(0xa0), c.g[V0][0]);
                    call_ptr(c, 0x00328f28, 0x0035bc40)?;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
                    c.g[V1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x50));
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x8));
                    c.g[A1][0] = 0x2;
                    c.g[V0][0] = ((c.g[S4][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xc));
                    if c.g[V0][0] != 0 {
                        c.g[V1][0] = c.g[S0][0];
                    }
                    c.g[A0][0] = ((c.g[S4][0] as i64) < (c.g[A0][0] as i64)) as u64;
                    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x28));
                    c.g[T0][0] = ((c.g[S4][0] as i64) < (c.g[T0][0] as i64)) as u64;
                    if c.g[A0][0] != 0 {
                        c.g[V0][0] = c.g[V1][0];
                    }
                    c.g[A2][0] = c.g[S1][0];
                    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x14));
                    c.g[A3][0] = c.g[SP][0];
                    if c.g[T0][0] != 0 {
                        c.g[S0][0] = c.g[V0][0];
                    }
                    c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    c.g[RA][0] = sx(0x0035bc88);
                    c.g[T0][0] = c.g[S0][0];
                    call_ptr(c, 0x003284b8, 0x0035bc88)?;
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    if c.g[V0][0] != 0u64 {
                        c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                        pc = 0x0035bcec;
                        continue;
                    }
                    pc = 0x0035bc98;
                    continue;
                }
                0x0035bc98 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                    if c.g[V0][0] != 0u64 {
                        c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                        pc = 0x0035bcec;
                        continue;
                    }
                    pc = 0x0035bca4;
                    continue;
                }
                0x0035bca4 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));
                    if c.g[V0][0] != 0u64 {
                        c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                        pc = 0x0035bcec;
                        continue;
                    }
                    pc = 0x0035bcb0;
                    continue;
                }
                0x0035bcb0 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xc));
                    if c.g[V0][0] != 0u64 {
                        c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                        pc = 0x0035bcec;
                        continue;
                    }
                    pc = 0x0035bcbc;
                    continue;
                }
                0x0035bcbc => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x10));
                    if c.g[V0][0] != 0u64 {
                        c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                        pc = 0x0035bcec;
                        continue;
                    }
                    pc = 0x0035bcc8;
                    continue;
                }
                0x0035bcc8 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x14));
                    if c.g[V0][0] != 0u64 {
                        c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                        pc = 0x0035bcec;
                        continue;
                    }
                    pc = 0x0035bcd4;
                    continue;
                }
                0x0035bcd4 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x18));
                    let t = c.g[V0][0] != 0u64;
                    c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                    if t {
                        pc = 0x0035bcec;
                        continue;
                    }
                    pc = 0x0035bce0;
                    continue;
                }
                0x0035bce0 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x1c));
                    let t = c.g[V0][0] == 0u64;
                    if t {
                        pc = 0x0035bcf4;
                        continue;
                    }
                    pc = 0x0035bcec;
                    continue;
                }
                0x0035bcec => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x0035bd1c;
                        continue;
                    }
                    pc = 0x0035bcf4;
                    continue;
                }
                0x0035bcf4 => {
                    c.cycles += 3;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                    c.g[A0][0] = 0u64;
                    pc = 0x0035bd00;
                    continue;
                }
                0x0035bd00 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[V0][0] != 0u64;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                    if t {
                        if back_edge_unwinds(c, 0x0035bcec) {
                            return Ok(());
                        }
                        pc = 0x0035bcec;
                        continue;
                    }
                    pc = 0x0035bd0c;
                    continue;
                }
                0x0035bd0c => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[A0][0] as i64) < 3i64) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x4));
                    if t {
                        if back_edge_unwinds(c, 0x0035bd00) {
                            return Ok(());
                        }
                        pc = 0x0035bd00;
                        continue;
                    }
                    pc = 0x0035bd18;
                    continue;
                }
                0x0035bd18 => {
                    c.cycles += 1;
                    c.g[V0][0] = 0x1;
                    pc = 0x0035bd1c;
                    continue;
                }
                0x0035bd1c => {
                    c.cycles += 2;
                    if c.g[V0][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x20));
                        pc = 0x0035bd34;
                        continue;
                    }
                    pc = 0x0035bd24;
                    continue;
                }
                0x0035bd24 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0035bd2c);
                    c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    call_ptr(c, 0x00317e50, 0x0035bd2c)?;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x10), 0u64);
                    c.g[V0][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x20));
                    pc = 0x0035bd34;
                    continue;
                }
                0x0035bd34 => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[S2][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[S1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x64));
                    if t {
                        if back_edge_unwinds(c, 0x0035bbe8) {
                            return Ok(());
                        }
                        pc = 0x0035bbe8;
                        continue;
                    }
                    pc = 0x0035bd40;
                    continue;
                }
                0x0035bd40 => {
                    c.cycles += 11;
                    c.g[V0][0] = c.g[S3][0];
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x90));
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x30));
                    c.lwc1(20, (c.g[SP][0] as u32).wrapping_add(0xa0));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xb0));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x0035ba88, 0x0035bd6c);
                    return Ok(());
                }
            }
        }
    });
}

/// Native resume of `rail_modifier_ctor_2` (converted from the `generated` body): any entry
/// other than 0x0035ba88, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn rail_modifier_ctor_2_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x0035ba88 => {
                    c.cycles += 70;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xb0));
                    c.g[V1][0] = 0xffffffffffff0000;
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.g[V0][0] = 0x490000;
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x90));
                    c.g[S3][0] = c.g[A0][0];
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x11d0));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.g[V1][0] = c.g[V1][0] | 0xffff;
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.g[S0][0] = c.g[A1][0];
                    c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.g[S1][0] = sx((c.g[S3][0] as u32).wrapping_add(0x10));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x30), c.g[RA][0]);
                    c.g[A2][0] = 0x30;
                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0xa0));
                    c.g[A1][0] = c.g[S1][0];
                    c.sw((c.g[S3][0] as u32).wrapping_add(0x30), c.g[V1][0]);
                    c.sw((c.g[S3][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    c.sw(c.g[S3][0] as u32, 0u64);
                    c.sw((c.g[S3][0] as u32).wrapping_add(0x4), 0u64);
                    c.g[V0][0] = c.lw(c.g[S0][0] as u32);
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x10));
                    c.g[A3][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x14));
                    let t = c.g[A3][0] as u32;
                    c.g[RA][0] = sx(0x0035baf4);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x0035baf4)?;
                    c.g[V1][0] = c.lw(c.g[S0][0] as u32);
                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x18));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x1c));
                    let t = c.g[V0][0] as u32;
                    c.g[RA][0] = sx(0x0035bb08);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x0035bb08)?;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[RA][0] = sx(0x0035bb14);
                    c.sw((c.g[S3][0] as u32).wrapping_add(0x40), c.g[V0][0]);
                    Callee {
                        addr: 0x0035c0e8,
                        f: ee::s11::RailModifier_BuildRailNodes,
                    }
                    .call(c, 0x0035bb14)?;
                    c.g[RA][0] = sx(0x0035bb1c);
                    call_ptr(c, 0x002d1be0, 0x0035bb1c)?;
                    c.g[A1][0] = c.g[S1][0];
                    c.g[S0][0] = c.g[V0][0];
                    c.g[A0][0] = c.g[SP][0];
                    c.g[RA][0] = sx(0x0035bb30);
                    c.g[S1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x44));
                    call_ptr(c, 0x00328f28, 0x0035bb30)?;
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
                    c.g[A3][0] = 0xffffffffffffffff;
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x50));
                    c.g[V1][0] = ((c.g[A3][0] as i64) < (c.g[V1][0] as i64)) as u64;
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xc));
                    if c.g[V1][0] != 0 {
                        c.g[V0][0] = c.g[S0][0];
                    }
                    c.g[A1][0] = ((c.g[A3][0] as i64) < (c.g[A1][0] as i64)) as u64;
                    c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x28));
                    c.g[A3][0] = ((c.g[A3][0] as i64) < (c.g[A2][0] as i64)) as u64;
                    if c.g[A1][0] != 0 {
                        c.g[A0][0] = c.g[V0][0];
                    }
                    c.g[A2][0] = c.g[S1][0];
                    c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x14));
                    c.g[A1][0] = 0x2;
                    if c.g[A3][0] == 0 {
                        c.g[A0][0] = c.g[V0][0];
                    }
                    c.g[RA][0] = sx(0x0035bb74);
                    c.g[A3][0] = c.g[SP][0];
                    call_ptr(c, 0x00328c20, 0x0035bb74)?;
                    c.g[RA][0] = sx(0x0035bb7c);
                    call_ptr(c, 0x002d1bd8, 0x0035bb7c)?;
                    c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                    c.g[A1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x30));
                    c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = c.g[A1][0] & 0xff;
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    c.g[V1][0] = c.lw(c.g[V0][0] as u32);

                    if c.g[V1][0] != 0u64 {
                        c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x44));
                        pc = 0x0035bba8;
                        continue;
                    }
                    pc = 0x0035bba0;
                    continue;
                }
                0x0035bba0 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[S5][0] = 0u64;
                    if t {
                        pc = 0x0035bbcc;
                        continue;
                    }
                    pc = 0x0035bba8;
                    continue;
                }
                0x0035bba8 => {
                    c.cycles += 7;
                    c.g[V0][0] = sx((c.g[A1][0] as u32) >> 8);
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                    c.g[V0][0] = sx((c.g[V1][0] as u32) >> 8);
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    if t {
                        pc = 0x0035bbc8;
                        continue;
                    }
                    pc = 0x0035bbc4;
                    continue;
                }
                0x0035bbc4 => {
                    c.cycles += 1;
                    c.g[V0][0] = 0u64;
                    pc = 0x0035bbc8;
                    continue;
                }
                0x0035bbc8 => {
                    c.cycles += 1;
                    c.g[S5][0] = c.g[V0][0];
                    pc = 0x0035bbcc;
                    continue;
                }
                0x0035bbcc => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x20));
                    c.g[S2][0] = 0u64;
                    let t = (c.g[V0][0] as i64) <= 0;
                    c.g[S1][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x24));
                    if t {
                        pc = 0x0035bd40;
                        continue;
                    }
                    pc = 0x0035bbdc;
                    continue;
                }
                0x0035bbdc => {
                    c.cycles += 3;
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 20);
                    c.g[S4][0] = 0xffffffffffffffff;
                    pc = 0x0035bbe8;
                    continue;
                }
                0x0035bbe8 => {
                    c.cycles += 44;
                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x6c));
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x70));
                    c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x14));
                    c.lwc1(2, (c.g[S1][0] as u32).wrapping_add(0x74));
                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x1c));
                    c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x18));
                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x78));
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x7c));
                    c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x24));
                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x80));
                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x2c));
                    c.g[RA][0] = sx(0x0035bc24);
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x28));
                    call_ptr(c, 0x002d1be0, 0x0035bc24)?;
                    c.g[S0][0] = c.g[V0][0];
                    c.g[A0][0] = c.g[SP][0];
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xa0));
                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                    c.g[RA][0] = sx(0x0035bc40);
                    c.sw((c.g[S0][0] as u32).wrapping_add(0xa0), c.g[V0][0]);
                    call_ptr(c, 0x00328f28, 0x0035bc40)?;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
                    c.g[V1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x50));
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x8));
                    c.g[A1][0] = 0x2;
                    c.g[V0][0] = ((c.g[S4][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xc));
                    if c.g[V0][0] != 0 {
                        c.g[V1][0] = c.g[S0][0];
                    }
                    c.g[A0][0] = ((c.g[S4][0] as i64) < (c.g[A0][0] as i64)) as u64;
                    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x28));
                    c.g[T0][0] = ((c.g[S4][0] as i64) < (c.g[T0][0] as i64)) as u64;
                    if c.g[A0][0] != 0 {
                        c.g[V0][0] = c.g[V1][0];
                    }
                    c.g[A2][0] = c.g[S1][0];
                    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x14));
                    c.g[A3][0] = c.g[SP][0];
                    if c.g[T0][0] != 0 {
                        c.g[S0][0] = c.g[V0][0];
                    }
                    c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    c.g[RA][0] = sx(0x0035bc88);
                    c.g[T0][0] = c.g[S0][0];
                    call_ptr(c, 0x003284b8, 0x0035bc88)?;
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);

                    if c.g[V0][0] != 0u64 {
                        c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                        pc = 0x0035bcec;
                        continue;
                    }
                    pc = 0x0035bc98;
                    continue;
                }
                0x0035bc98 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));

                    if c.g[V0][0] != 0u64 {
                        c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                        pc = 0x0035bcec;
                        continue;
                    }
                    pc = 0x0035bca4;
                    continue;
                }
                0x0035bca4 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));

                    if c.g[V0][0] != 0u64 {
                        c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                        pc = 0x0035bcec;
                        continue;
                    }
                    pc = 0x0035bcb0;
                    continue;
                }
                0x0035bcb0 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xc));

                    if c.g[V0][0] != 0u64 {
                        c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                        pc = 0x0035bcec;
                        continue;
                    }
                    pc = 0x0035bcbc;
                    continue;
                }
                0x0035bcbc => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x10));

                    if c.g[V0][0] != 0u64 {
                        c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                        pc = 0x0035bcec;
                        continue;
                    }
                    pc = 0x0035bcc8;
                    continue;
                }
                0x0035bcc8 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x14));

                    if c.g[V0][0] != 0u64 {
                        c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                        pc = 0x0035bcec;
                        continue;
                    }
                    pc = 0x0035bcd4;
                    continue;
                }
                0x0035bcd4 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x18));
                    let t = c.g[V0][0] != 0u64;
                    c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                    if t {
                        pc = 0x0035bcec;
                        continue;
                    }
                    pc = 0x0035bce0;
                    continue;
                }
                0x0035bce0 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x1c));
                    let t = c.g[V0][0] == 0u64;

                    if t {
                        pc = 0x0035bcf4;
                        continue;
                    }
                    pc = 0x0035bcec;
                    continue;
                }
                0x0035bcec => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x0035bd1c;
                        continue;
                    }
                    pc = 0x0035bcf4;
                    continue;
                }
                0x0035bcf4 => {
                    c.cycles += 3;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                    c.g[A0][0] = 0u64;
                    pc = 0x0035bd00;
                    continue;
                }
                0x0035bd00 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[V0][0] != 0u64;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                    if t {
                        if back_edge_unwinds(c, 0x0035bcec) {
                            return Ok(());
                        }
                        pc = 0x0035bcec;
                        continue;
                    }
                    pc = 0x0035bd0c;
                    continue;
                }
                0x0035bd0c => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[A0][0] as i64) < 3i64) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x4));
                    if t {
                        if back_edge_unwinds(c, 0x0035bd00) {
                            return Ok(());
                        }
                        pc = 0x0035bd00;
                        continue;
                    }
                    pc = 0x0035bd18;
                    continue;
                }
                0x0035bd18 => {
                    c.cycles += 1;
                    c.g[V0][0] = 0x1;
                    pc = 0x0035bd1c;
                    continue;
                }
                0x0035bd1c => {
                    c.cycles += 2;

                    if c.g[V0][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x20));
                        pc = 0x0035bd34;
                        continue;
                    }
                    pc = 0x0035bd24;
                    continue;
                }
                0x0035bd24 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0035bd2c);
                    c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    call_ptr(c, 0x00317e50, 0x0035bd2c)?;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x10), 0u64);
                    c.g[V0][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x20));
                    pc = 0x0035bd34;
                    continue;
                }
                0x0035bd34 => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[S2][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[S1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x64));
                    if t {
                        if back_edge_unwinds(c, 0x0035bbe8) {
                            return Ok(());
                        }
                        pc = 0x0035bbe8;
                        continue;
                    }
                    pc = 0x0035bd40;
                    continue;
                }
                0x0035bd40 => {
                    c.cycles += 11;
                    c.g[V0][0] = c.g[S3][0];
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x90));
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x30));
                    c.lwc1(20, (c.g[SP][0] as u32).wrapping_add(0xa0));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xb0));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x0035ba88, 0x0035bd6c);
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

    use crate::game::ai::control::handplantcontrol::tests::oc425_install;

    use crate::difftest::fakes;
    use crate::difftest::fakes::covered;
    use crate::difftest::fakes::machine;
    use crate::difftest::fakes::vtable;
    use crate::difftest::fakes::FAKE;
    use crate::difftest::fakes::LOG_RESULTS;

    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    pub(crate) use crate::game::input::inputmap::tests::put_f32;

    use ssx3_ee as ee;
    use ssx3_ee_rt::funcs::GuestFn;

    #[test]
    fn multi_spline_modifier_v24_matches() {
        covered(
            ssx3_ee::s11::f_0035a918__generated,
            multi_spline_modifier_v24,
            200,
            &|c, seed| {
                let mut r = machine(c, seed, 0x35a918, 1);
                let vt = vtable(c, &mut r, &[0x18]);
                let selfp = DATA;
                let world = DATA + 0x4000;
                c.bus.write32(GAME_GP.wrapping_sub(0x848), world);
                c.bus.write32(world + 0x84, DATA + 0x4100);
                c.bus.write32(DATA + 0x4100 + 0x20, DATA + 0x4400);
                let elems = DATA + 0x1000;
                let insts = DATA + 0x3000;
                c.g[A0][0] = selfp as u64;
                c.bus
                    .write32(selfp + 0x30, if seed % 2 == 0 { 0 } else { 1 });
                c.bus.write32(selfp + 4, if seed % 3 == 0 { 1 } else { 2 });
                c.bus.write32(selfp + 0x3c, elems);
                c.bus.write32(selfp + 0x44, insts);
                put_f32(c, selfp + 0x18, 0);
                if seed % 2 != 0 {
                    c.bus.write32(selfp, vt);
                }
                for i in 0..2 {
                    c.bus
                        .write32(insts + 4 * i, DATA + 0x5000 + 0x100 * i as u32);
                }
            },
        );
    }

    #[test]
    fn multi_spline_modifier_v11_matches() {
        covered(
            ssx3_ee::s11::f_0035b418__generated,
            multi_spline_modifier_v11,
            200,
            &|c, seed| {
                let mut r = machine(c, seed, 0x35b418, 5);
                let selfp = DATA;
                let world = DATA + 0x4000;
                let model = DATA + 0x7000;
                let modelobj = DATA + 0x8000;
                c.bus.write32(GAME_GP.wrapping_add(0x2a90), world);
                // vt used for slots 43 and 93 (w + 0x10d8).
                let vt1 = DATA + 0x5000;
                c.bus.write32(world + 0x10d8, vt1);
                c.bus.write16(vt1 + 0x158, 0);
                c.bus.write32(vt1 + 0x15c, FAKE);
                c.bus.write16(vt1 + 0x2e8, 0);
                c.bus.write32(vt1 + 0x2ec, FAKE + 0x10);
                // model -> object vtable slots 33 and 5.
                c.bus.write32(model + 0xc, modelobj);
                let vt2 = DATA + 0x6000;
                c.bus.write32(modelobj + 0xc, vt2);
                c.bus.write16(vt2 + 0x108, 0);
                c.bus.write32(vt2 + 0x10c, FAKE + 0x20);
                c.bus.write16(vt2 + 0x28, 0);
                c.bus.write32(vt2 + 0x2c, FAKE + 0x30);
                c.g[A0][0] = selfp as u64;
                c.bus.write32(selfp, 0);
                c.bus.write32(selfp + 4, if seed % 4 == 0 { 1 } else { 2 });
                c.bus
                    .write32(selfp + 0x30, if seed % 5 == 0 { 0 } else { 1 });
                c.bus.write32(selfp + 0x38, r.next_u32() % 2);
                c.bus.write32(selfp + 0x3c, DATA + 0x1000);
                c.bus.write32(selfp + 0x40, model);
                c.bus.write32(selfp + 0x44, DATA + 0x3000);
                c.bus.write32(selfp + 0x1c, 0);
                let forced = if seed % 3 == 0 { 1 } else { 2 };
                c.bus.write32(LOG_RESULTS + 4, forced);
                c.bus.write32(LOG_RESULTS + 8, forced);
                for i in 0..2 {
                    c.bus
                        .write32(DATA + 0x3000 + 4 * i, DATA + 0x9000 + 0x100 * i as u32);
                }
            },
        );
    }

    // -------------------------------------------------- MultiSplineModifier_Update

    /// Runs a guest function to completion as a setup step (returns v0).
    pub(crate) fn oc259_run(c: &mut Cpu, addr: u32, f: GuestFn, args: &[u64]) -> u64 {
        const BACK: u32 = 0x0000_7770;
        for (i, a) in args.iter().enumerate() {
            c.g[[A0, A1, A2, A3][i]][0] = *a;
        }
        c.g[RA][0] = BACK as u64;
        c.pc = addr;
        f(c);
        assert_eq!(c.pc, BACK, "setup call {addr:#x} did not return");
        c.g[V0][0]
    }

    // ------------------------------------------------------ SplineModifier_Save

    use crate::difftest::fill;

    pub(crate) use crate::game::lib::snd::tests::oc375_machine;
    pub(crate) use crate::game::lib::snd::tests::oc375_script;

    /// RailModifier_ctor: the model's object keeps its own box (a fake
    /// method) or not (a real leaf returning 0: the model box grown by 100,
    /// VU0); the entry inserted into an empty hash node by the real
    /// SpatialHash insert (allocation faked); no rail track, a track with
    /// no packed pointer, or 1-3 segments whose hash nodes' bucket blocks
    /// are empty (freed) or hold a word in each position checked.
    #[test]
    fn rail_modifier_ctor_matches() {
        covered(
            ee::s11::f_0035b708__generated,
            rail_modifier_ctor,
            300,
            &|c, seed| {
                let mut r = oc375_machine(c, seed, 0x0035_b708, 12);
                c.pc = 0x0035_b708;
                let frame = crate::difftest::SP - 0xc0;
                let me = DATA + 0x100;
                let desc = DATA + 0x200;
                let model = DATA + 0x300;
                let obj = DATA + 0x380;
                let vt = DATA + 0x3c0;
                let nash = DATA + 0x4000;
                fill(c, &mut r, me, 0x14);
                c.bus.write32(me + RAIL_MOD_ENTRY, DATA + 0x900);
                let track_ix = r.next_u32() % 3;
                let sub = r.next_u32() % 2;
                c.bus.write32(desc + 4, track_ix | sub << 8);
                c.bus.write32(desc + 8, r.next_u32());
                c.bus.write32(model + 0xc, obj);
                c.bus.write32(obj + 0xc, vt);
                c.bus.write16(vt + 0x160, 0);
                c.bus.write32(
                    vt + 0x164,
                    if seed % 2 == 0 {
                        0x0014_06c0
                    } else {
                        fakes::FAKE
                    },
                );
                for i in 0..6 {
                    c.bus
                        .write32(model + 0x60 + 4 * i, r.f32(500.0) & 0x7fff_ffff);
                }
                // The key words the original reads back from its stack.
                for off in [4u32, 8, 0xc] {
                    c.bus.write32(frame + off, r.next_u32() % 50);
                }
                for off in [0x24u32, 0x28, 0x2c] {
                    c.bus.write32(
                        frame + off,
                        if r.next_u32() % 2 == 0 {
                            5
                        } else {
                            (-5i32) as u32
                        },
                    );
                }
                // Hash nodes: the root's slot empty, the others' bucket blocks.
                for i in 0..0x30 {
                    c.bus.write32(nash + 4 * i, 0);
                }
                for (k, off) in [0x14u32, 0x28, 0x3c, 0x50, 0x64, 0x78, 0x8c]
                    .into_iter()
                    .enumerate()
                {
                    let block = DATA + 0x4800 + 0x40 * k as u32;
                    c.bus.write32(nash + off + 0x10, block);
                    for w in 0..11 {
                        c.bus.write32(block + 4 * w, 0);
                    }
                    if r.next_u32() % 3 != 0 {
                        c.bus
                            .write32(block + 4 * (r.next_u32() % 11), r.next_u32() | 1);
                    }
                }
                // World -> rail table -> track -> packed segment list.
                let world = DATA + 0x600;
                let v = DATA + 0x640;
                let a = DATA + 0x680;
                let t = DATA + 0x6c0;
                let b = DATA + 0x700;
                let track = DATA + 0x5800;
                c.bus.write32(world, v);
                c.bus.write32(v + 8, a);
                for i in 0..3 {
                    c.bus.write32(a + 4 * i, if i == 2 { 0 } else { t });
                }
                c.bus.write32(t + 0x44, b);
                c.bus.write32(b, track << 6);
                c.bus.write32(b + 4, 0x40);
                let segs = r.next_u32() % 4;
                c.bus.write32(track + 0x20, segs);
                c.bus.write32(track + 0x24, DATA + 0x5900);
                for k in 0..3u32 {
                    let seg = DATA + 0x5900 + 0x100 * k;
                    c.bus.write32(seg + 0x64, seg + 0x100);
                    for i in 0..6 {
                        c.bus.write32(seg + 0x6c + 4 * i, r.f32(500.0));
                    }
                }
                oc375_script(c, 0x002d_1be0, nash);
                oc375_script(c, 0x002d_1bd8, world);
                oc375_script(c, 0x0031_7d70, DATA + 0x5000);
                c.g[A0][0] = sx(me);
                c.g[A1][0] = sx(desc);
                c.g[A2][0] = sx(model);
            },
        );
    }

    use crate::difftest::fakes::fall_back;
    use crate::difftest::fakes::hook;

    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    pub(crate) use crate::game::ai::control::handplantcontrol::tests::OC425_CTRL;
    pub(crate) use crate::game::scripter::ssxscriptengine::tests::oc423_fake;
    pub(crate) use crate::game::scripter::ssxscriptengine::tests::oc423_fake_call;
    pub(crate) use crate::game::scripter::ssxscriptengine::tests::w_5 as w_2;
    pub(crate) use crate::game::scripter::ssxscriptengine::tests::OC423_CTRL;
    pub(crate) use crate::game::scripter::ssxscriptengine::tests::OC423_MAGIC;
    pub(crate) use crate::game::scripter::ssxscriptengine::tests::OC423_RET;

    pub(crate) use crate::game::ai::ai::tests::oc425_machine;
    pub(crate) use crate::game::ai::control::handplantcontrol::tests::OC425_TARGETS;

    oc423_fake!(
        oc423_fake_world_obj_get_bound_box,
        OC423_PREV_WORLD_OBJ_GET_BOUND_BOX,
        0x0035_0570,
        ee::s11::f_00350570__generated
    );

    oc423_fake!(
        oc423_fake_get_nash,
        OC423_PREV_GET_NASH,
        0x002d_1be0,
        ee::s09::f_002d1be0__generated
    );

    oc423_fake!(
        oc423_fake_nash_insert,
        OC423_PREV_NASH_INSERT,
        0x0032_8f28,
        ee::s10::f_00328f28__generated
    );

    oc423_fake!(
        oc423_fake_nash_insert_box,
        OC423_PREV_NASH_INSERT_BOX,
        0x0032_8c20,
        ee::s10::f_00328c20__generated
    );

    /// One to four nodes (1 to 3 loop iterations) around a position with
    /// random floats; the spatial-structure calls faked (their float/int
    /// stack-buffer words select the conditional moves).
    #[test]
    fn multi_spline_modifier_insert_node_instances_matches() {
        hook(
            addr_of_mut!(ee::s11::OVERRIDE_00350570),
            oc423_fake_world_obj_get_bound_box,
            &OC423_PREV_WORLD_OBJ_GET_BOUND_BOX,
        );
        hook(
            addr_of_mut!(ee::s09::OVERRIDE_002D1BE0),
            oc423_fake_get_nash,
            &OC423_PREV_GET_NASH,
        );
        hook(
            addr_of_mut!(ee::s10::OVERRIDE_00328F28),
            oc423_fake_nash_insert,
            &OC423_PREV_NASH_INSERT,
        );
        hook(
            addr_of_mut!(ee::s10::OVERRIDE_00328C20),
            oc423_fake_nash_insert_box,
            &OC423_PREV_NASH_INSERT_BOX,
        );
        fakes::covered(
            ee::s11::f_0035a5f8__generated,
            multi_spline_modifier_insert_node_instances,
            200,
            &|c, seed| {
                let mut r = machine(c, seed, 0x0035_a5f8, 10);
                w_2(c, OC423_CTRL, OC423_MAGIC);
                for i in 0..8u32 {
                    w_2(c, OC423_RET + 4 * i, DATA + 0x1_0000 + 0x100 * i);
                }
                let this = DATA;
                let instance = DATA + 0x1000;
                let nodes = DATA + 0x3000;
                let node_instances = DATA + 0x4000;
                w_2(c, this + 4, 1 + seed % 4);
                w_2(c, this + 0x18, r.f32(4.0));
                w_2(c, this + 0x3c, nodes);
                w_2(c, this + 0x40, instance);
                w_2(c, this + 0x44, node_instances);
                w_2(c, instance + 0xc, DATA + 0x1100);
                for i in 0..4u32 {
                    let item = DATA + 0x5000 + 0x100 * i;
                    w_2(c, node_instances + 4 * i, item);
                    for k in 0..4u32 {
                        w_2(c, item + 0x40 + 4 * k, r.f32(10.0));
                    }
                }
                for i in 0..0x200u32 {
                    w_2(c, nodes + 4 * i, r.next_u32());
                }
                c.g[A0][0] = this as u64;
            },
        );
    }

    /// Force the result of every fake call to `target` (v0 and/or f0).
    pub(crate) fn oc425_force_target(c: &mut Cpu, target: u32, v0: Option<u32>, f0: Option<u32>) {
        for k in 0..14 {
            let at = OC425_TARGETS + 0x10 * k;
            if c.bus.read32(at) == 0 {
                c.bus.write32(at, target);
                c.bus
                    .write32(at + 4, v0.is_some() as u32 | (f0.is_some() as u32) << 1);
                c.bus.write32(at + 8, v0.unwrap_or(0));
                c.bus.write32(at + 12, f0.unwrap_or(0));
                return;
            }
        }
        panic!("too many forced targets");
    }

    /// `RailModifier_v01` (the destructor): the node's spatial-hash slot empty
    /// or still used, splines with 0..3 segments (or none: no table entry),
    /// `flags & 1` set or clear, with the Nash, the instance table, the key
    /// builder, hash remove/insert, delete and list unlink as fakes (some
    /// unwinding); the key signs come from the fixture.
    #[test]
    fn rail_modifier_dtor_matches() {
        oc425_install();
        covered(
            ee::s11::f_0035bd70__generated,
            rail_modifier_dtor,
            300,
            &|c, seed| {
                let mut r = oc425_machine(c, seed, 0x0035_bd70, 16);
                c.pc = 0x0035_bd70;
                let me = DATA + 0x1000;
                let nash = DATA + 0x3000;
                let world = DATA + 0xe800;
                let p1 = DATA + 0xe000;
                let table = DATA + 0xb000;
                let ent = DATA + 0xc000;
                let arr = DATA + 0xd000;
                let spline = DATA + 0xa000;
                c.bus.write32(OC425_CTRL + 4, r.next_u32());
                c.bus.write32(OC425_CTRL + 8, r.next_u32());
                c.bus.write32(OC425_CTRL + 12, r.next_u32());
                // The node's hash slots: pointers to eight-word blocks.
                for k in 0..8u32 {
                    let block = DATA + 0x8000 + 0x100 * k;
                    c.bus.write32(nash + 0x10 + 0x14 * k, block);
                    for w in 0..8u32 {
                        let used = r.next_u32() % 4 == 0;
                        c.bus
                            .write32(block + 4 * w, if used { r.next_u32() } else { 0 });
                    }
                }
                c.bus.write32(nash + 0xa0, r.next_u32());
                c.bus.write32(me + 0x44, DATA + 0x2000);
                c.bus.write32(me + 0x30, 0x201);
                c.bus.write32(world, p1);
                c.bus.write32(p1 + 8, table);
                c.bus
                    .write32(table + 4, if seed % 6 == 5 { 0 } else { ent });
                c.bus.write32(ent + 0x44, arr);
                c.bus.write32(
                    arr + 8,
                    if seed % 7 == 6 {
                        0
                    } else {
                        (spline >> 2) << 8 | 1
                    },
                );
                c.bus.write32(spline + 0x20, r.next_u32() % 4);
                c.bus.write32(spline + 0x24, DATA + 0x10000);
                for k in 0..3u32 {
                    let seg = DATA + 0x10000 + 0x100 * k;
                    crate::difftest::fill(c, &mut r, seg + 0x6c, 6);
                    c.bus.write32(seg + 0x64, DATA + 0x10000 + 0x100 * (k + 1));
                }
                oc425_force_target(c, 0x002d_1be0, Some(nash), None);
                oc425_force_target(c, 0x002d_1bd8, Some(world), None);
                c.g[A0][0] = sx(me);
                c.g[A1][0] = if seed % 2 == 0 {
                    r.next_u32() as u64 & !1
                } else {
                    r.next_u32() as u64 | 1
                };
            },
        );
    }

    use crate::difftest::fakes::fake_call;

    /// The gated fakes answer only while this word is set in the machine's RAM.
    pub(crate) const OC609_GATE: u32 = DATA + 0x20_0000;

    pub(crate) const OC609_MAGIC: u32 = 0x0609_0609;

    pub(crate) const OC609_THIS: u32 = DATA + 0x3000;

    pub(crate) const OC609_STREAM: u32 = DATA + 0x1000;

    pub(crate) const OC609_NODES: u32 = DATA + 0x3100;

    pub(crate) static OC609_PREV_LOAD_PATH: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC609_PREV_ALLOC_ARRAYS: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC609_PREV_CLONE: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC609_PREV_INSERT: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC609_PREV_ALLOC_INSTANCE: AtomicUsize = AtomicUsize::new(0);

    /// Gate-on: log the call as a fake; gate-off: the body the slot held.
    pub(crate) fn oc609_gated(
        c: &mut Cpu,
        target: u32,
        prev: &AtomicUsize,
        generated: fn(&mut Cpu),
    ) {
        if c.bus.read32(OC609_GATE) != OC609_MAGIC {
            return fall_back(c, prev, generated);
        }
        fake_call(c, target);
    }

    pub(crate) fn oc609_fake_load_path(c: &mut Cpu) {
        oc609_gated(
            c,
            0x0034_5570,
            &OC609_PREV_LOAD_PATH,
            ssx3_ee::s11::f_00345570__generated,
        )
    }

    pub(crate) fn oc609_fake_alloc_arrays(c: &mut Cpu) {
        oc609_gated(
            c,
            0x0035_a328,
            &OC609_PREV_ALLOC_ARRAYS,
            ssx3_ee::s11::f_0035a328__generated,
        )
    }

    pub(crate) fn oc609_fake_clone(c: &mut Cpu) {
        oc609_gated(
            c,
            0x0035_a458,
            &OC609_PREV_CLONE,
            ssx3_ee::s11::f_0035a458__generated,
        )
    }

    pub(crate) fn oc609_fake_insert(c: &mut Cpu) {
        oc609_gated(
            c,
            0x0035_a5f8,
            &OC609_PREV_INSERT,
            ssx3_ee::s11::f_0035a5f8__generated,
        )
    }

    pub(crate) fn oc609_fake_alloc_instance(c: &mut Cpu) {
        oc609_gated(
            c,
            0x0035_11d0,
            &OC609_PREV_ALLOC_INSTANCE,
            ssx3_ee::s11::f_003511d0__generated,
        )
    }

    pub(crate) fn oc609_hook_fakes() {
        hook(
            addr_of_mut!(ssx3_ee::s11::OVERRIDE_00345570),
            oc609_fake_load_path,
            &OC609_PREV_LOAD_PATH,
        );
        hook(
            addr_of_mut!(ssx3_ee::s11::OVERRIDE_0035A328),
            oc609_fake_alloc_arrays,
            &OC609_PREV_ALLOC_ARRAYS,
        );
        hook(
            addr_of_mut!(ssx3_ee::s11::OVERRIDE_0035A458),
            oc609_fake_clone,
            &OC609_PREV_CLONE,
        );
        hook(
            addr_of_mut!(ssx3_ee::s11::OVERRIDE_0035A5F8),
            oc609_fake_insert,
            &OC609_PREV_INSERT,
        );
        hook(
            addr_of_mut!(ssx3_ee::s11::OVERRIDE_003511D0),
            oc609_fake_alloc_instance,
            &OC609_PREV_ALLOC_INSTANCE,
        );
    }

    /// Stream with a vtable whose slots 0x10 and 0x18 are fakes; the frame
    /// with a random model count (0 skips the instance loop).
    pub(crate) fn oc609_setup(c: &mut Cpu, seed: u32) {
        oc609_hook_fakes();
        let mut r = machine(c, seed, 0x0035_a118, 8);
        c.bus.write32(OC609_GATE, OC609_MAGIC);
        let vt = vtable(c, &mut r, &[0x10, 0x18]);
        c.bus.write32(OC609_STREAM, vt);
        c.g[A0][0] = sx(OC609_THIS);
        c.g[A1][0] = sx(OC609_STREAM);
        c.bus.write32(OC609_THIS + 4, seed % 4);
        c.bus.write32(OC609_THIS + 0x44, OC609_NODES);
        c.pc = 0x0035_a118;
    }

    #[test]
    fn multispline_modifier_ctor_2_matches() {
        covered(
            ssx3_ee::s11::f_0035a118__generated,
            multispline_modifier_ctor_2,
            200,
            &|c, seed| oc609_setup(c, seed),
        );
    }

    #[test]
    fn multi_spline_modifier_remove_node_instances_matches() {
        check(
            ee::s11::f_0035a780__generated,
            multi_spline_modifier_remove_node_instances,
            200,
            &|c, seed| {
                machine(c, seed, 0xa780, 0);
                c.g[A0][0] = DATA as u64;
                c.g[A1][0] = (seed % 2) as u64;
                c.pc = 0x0035a780;
            },
        );
    }

    pub(crate) use crate::game::object::flexrailnode::tests::OC687_HANDLE;

    pub(crate) use crate::game::object::flexrailnode::tests::FIX;

    pub(crate) use crate::game::object::flexrailnode::tests::oc687_gate;
    pub(crate) use crate::game::object::flexrailnode::tests::oc687_install_fakes;

    pub(crate) use crate::game::object::animnode::tests::oc687_stream;

    /// `RailModifier_ctor_2`: the instance handle goes through the world's two
    /// level table to an instance record with 0..3 rail nodes (or to none:
    /// handle not found), the stream reads and the spatial calls are fakes.
    #[test]
    fn rail_modifier_ctor_2_matches() {
        oc687_install_fakes();
        fakes::covered(
            ee::s11::f_0035ba88__generated,
            rail_modifier_ctor_2,
            300,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x35_ba88, 12);
                oc687_gate(c);
                c.pc = 0x0035_ba88;
                let (me, st) = (FIX, FIX + 0x1000);
                let (world, w1, t1, e, t2, inst, nodes) = (
                    FIX + 0x2000,
                    FIX + 0x2100,
                    FIX + 0x2200,
                    FIX + 0x2300,
                    FIX + 0x2400,
                    FIX + 0x3000,
                    FIX + 0x4000,
                );
                oc687_stream(c, &mut r, st);
                c.bus.write32(GAME_GP + 0x16c8, world);
                c.bus.write32(world, w1);
                c.bus.write32(w1 + 8, t1);
                let (lo, hi) = (r.next_u32() % 8, r.next_u32() % 8);
                c.bus.write32(OC687_HANDLE, lo | hi << 8);
                c.bus
                    .write32(t1 + lo * 4, if seed % 5 == 0 { 0 } else { e });
                c.bus.write32(e + 0x44, t2);
                let x = if seed % 7 == 1 {
                    r.next_u32() & 0xff
                } else {
                    (inst >> 2) << 8 | (r.next_u32() & 0xff)
                };
                c.bus.write32(t2 + hi * 4, x);
                let n = (seed / 5) % 4;
                c.bus.write32(inst + 0x20, n);
                c.bus.write32(inst + 0x24, nodes);
                for k in 0..4 {
                    let nd = nodes + 0x100 * k;
                    for i in 0..0x40 {
                        c.bus.write32(nd + 4 * i, r.f32(4.0));
                    }
                    c.bus
                        .write32(nd + 0x64, if k < 3 { nodes + 0x100 * (k + 1) } else { 0 });
                }
                c.g[A0][0] = me as u64;
                c.g[A1][0] = st as u64;
            },
        );
    }
}
