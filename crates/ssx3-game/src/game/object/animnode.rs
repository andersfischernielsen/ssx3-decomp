//! `src/object/animnode.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;
use crate::abi::r32;
use crate::call::call_ptr;
use crate::call::guest;

use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;
use crate::call::VSlot;
use crate::events::deliver_event_here;
use crate::events::event_due;

use crate::guest::Addr;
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
        0x0034_e600,
        anim_object_get_node_position,
        "AnimObject_GetNodePosition",
    ),
    (0x0034_e698, anim_object_v42, "AnimObject_v42"),
    (
        0x0034_e798,
        anim_object_compute_node_velocities,
        "AnimObject_ComputeNodeVelocities",
    ),
    (0x0034_ed88, floating_ctor_2_2, "Floating_ctor_2"),
];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {}

/// Cross-shard direct calls the generator emitted as `call_indirect(c, addr)`.
pub(crate) mod table {}

/// `void AnimObject_GetNodePosition(AnimObject *obj, int node, void *out,
/// void *arg)` (0x34e600): if `node` equals `obj->selected(+0x2c)`, copy the
/// node's 16-byte position (from `*(obj->model(+0x20))->+0x30` via a virtual
/// call) to `out` and to the stack; else copy the node's entry (at
/// `out = obj->model + node*0x40 + 0x40`, via a virtual call) to `out`.
pub fn anim_object_get_node_position(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 8;
        let frame = Frame::open(c, 0x640);
        let obj = abi::arg(c, 0);
        let t0 = obj.wrapping_add(0x14);
        c.g[T0][0] = sx(t0);
        frame.save(c, S1, 0x620);
        frame.save(c, S0, 0x630);
        frame.save_ra(c, 0x610);
        let selected = Addr(obj).off(0x2c).lw(c);
        c.g[V0][0] = selected;
        let matches = abi::arg64(c, 1) == selected;
        c.g[S1][0] = abi::arg64(c, 3);
        if matches {
            c.cycles += 10;
            let vt = Addr(obj).off(0x20).lw(c);
            c.g[V1][0] = vt;
            c.g[A1][0] = abi::arg64(c, 2);
            let m = VSlot::read(c, vt, 0xe8);
            c.g[A0][0] = m.this(t0 as u64);
            c.g[V0][0] = m.func;
            call_ptr(c, m.func as u32, 0x0034_e638)?;
            c.lq(3, (c.g[V0][0] as u32).wrapping_add(0x30));
            c.sq(3, c.g[S1][0] as u32);
            c.sq(3, c.g[SP][0] as u32);
        } else {
            c.cycles += 14;
            let idx = abi::arg(c, 2);
            c.g[S0][0] = sx(idx << 6);
            let vt = Addr(obj).off(0x20).lw(c);
            c.g[A3][0] = vt;
            c.g[A1][0] = sx(abi::arg(c, 1).wrapping_add(0x10));
            c.g[V0][0] = 0x17;
            c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
            c.g[V1][0] = u64::MAX;
            let m = VSlot::read(c, vt, 0x108);
            c.g[A0][0] = m.this(t0 as u64);
            c.g[V0][0] = m.func;
            call_ptr(c, m.func as u32, 0x0034_e670)?;
            c.g[V1][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[SP][0] as u32));
            c.lq(2, (c.g[V1][0] as u32).wrapping_add(0x40));
            c.sq(2, c.g[S1][0] as u32);
            c.sq(2, c.g[SP][0] as u32);
        }
        c.cycles += 5;
        frame.restore(c, S0, 0x630);
        frame.restore(c, S1, 0x620);
        frame.restore_ra(c, 0x610);
        frame.close(c);
        Ok(())
    })
}

pub(crate) mod aoani {}

// ---------------------------------------------------------------------------
// AnimObject_ComputeNodeVelocities (0x0034e798)

/// `IntersectInfo_EvalDerivative` (0x00351660).
pub(crate) const INTERSECT_INFO_EVAL_DERIVATIVE_CALL: Callee = Callee {
    addr: 0x0035_1660,
    f: ee::s11::IntersectInfo_EvalDerivative,
};

/// `void AnimObject::ComputeNodeVelocities(this)` (0x34e798): per active node, take the animation derivative (position and rotation rates, scaled by the anim speed and frame time), rotate by the node and bone matrices, add the parent bone's motion (lever arm cross product) and store the result in the per-bone delta table (+0x4c). Clears +0x10.
pub fn anim_object_compute_node_velocities(c: &mut Cpu) {
    guest(c, |c| {
        let frame = Frame { size: 0x180 };
        'b_34e7f8: {
            c.cycles += 19;
            Frame::open(c, 0x180);
            frame.save(c, S0, 0x150);
            frame.save(c, S1, 0x140);
            frame.save(c, S2, 0x130);
            c.g[S1][0] = c.g[A0][0];
            frame.save(c, S3, 0x120);
            frame.save(c, S4, 0x110);
            frame.save(c, S5, 0x100);
            frame.save(c, S6, 0xf0);
            frame.save(c, S7, 0xe0);
            frame.save(c, FP, 0xd0);
            frame.save_ra(c, 0xc0);
            frame.save_fpr(c, 22, 0x170);
            frame.save_fpr(c, 21, 0x168);
            frame.save_fpr(c, 20, 0x160);
            c.g[V0][0] = c.lhu(r32(c, S1).wrapping_add(0x26));
            c.g[V0][0] = c.g[V0][0] & 0x1;
            let t = c.g[V0][0] == 0u64;
            c.g[S0][0] = sx(r32(c, S1).wrapping_add(0x14));
            if t {
                break 'b_34e7f8;
            } else {
                c.cycles += 5;
                c.g[V0][0] = c.lw(r32(c, S1).wrapping_add(0x20));
                c.g[A0][0] = c.lh(r32(c, V0).wrapping_add(0x198));
                c.g[V1][0] = c.lw(r32(c, V0).wrapping_add(0x19c));
                let t = c.g[V1][0] as u32;
                c.g[A0][0] = sx(r32(c, S0).wrapping_add(r32(c, A0)));
                call_ptr(c, t, 0x0034_e7f8)?;
                break 'b_34e7f8;
            }
        }
        'b_34eb60: {
            c.cycles += 7;
            c.g[V1][0] = c.lw(r32(c, S0).wrapping_add(0x18));
            c.g[S6][0] = 0u64;
            c.g[S4][0] = 0u64;
            c.g[S5][0] = c.lw(r32(c, V1).wrapping_add(0x80));
            c.g[V0][0] = c.lw(r32(c, S5).wrapping_add(0x4));
            let t = (c.g[V0][0] as i64) <= 0;
            c.g[S2][0] = c.lw(r32(c, S5).wrapping_add(0x8));
            if t {
                break 'b_34eb60;
            } else {
                c.cycles += 7;
                c.g[V0][0] = 0x500000;
                c.lwc1(22, r32(c, GP).wrapping_sub(0x2aa4));
                c.g[AT][0] = 0x3f80_0000;
                c.mtc1(1, 21);
                c.g[S7][0] = sx(r32(c, V0).wrapping_sub(0xee0));
                c.g[FP][0] = sx(r32(c, SP).wrapping_add(0x40));
                'l_34e830: loop {
                    'b_34eb4c: {
                        c.cycles += 12;
                        c.g[A0][0] = c.lw(r32(c, S1).wrapping_add(0x4c));
                        c.g[S3][0] = sx(r32(c, S4) << 5);
                        c.lq(2, r32(c, S7));
                        c.g[A0][0] = sx(r32(c, S3).wrapping_add(r32(c, A0)));
                        c.sq(2, r32(c, A0));
                        c.g[V1][0] = c.lw(r32(c, S1).wrapping_add(0x4c));
                        c.lq(2, r32(c, S7));
                        c.g[V1][0] = sx(r32(c, S3).wrapping_add(r32(c, V1)));
                        c.sq(2, r32(c, V1).wrapping_add(0x10));
                        c.g[A0][0] = c.lw(r32(c, S2).wrapping_add(0x8));
                        let t = c.g[A0][0] == 0u64;
                        c.g[V0][0] = 0xd0;
                        if t {
                            break 'b_34eb4c;
                        } else {
                            'b_34eb28: {
                                c.cycles += 130;
                                c.g[A1][0] = c.lw(r32(c, S1).wrapping_add(0x20));
                                c.mult(0, 2, 22, 2);
                                c.g[S0][0] = c.lw(r32(c, S1).wrapping_add(0x48));
                                c.g[A0][0] = c.lh(r32(c, A1).wrapping_add(0x1a8));
                                c.g[S6][0] = sx(r32(c, S6).wrapping_add(0x1));
                                c.g[V1][0] = c.lw(r32(c, A1).wrapping_add(0x1ac));
                                c.g[A0][0] = sx(r32(c, S1).wrapping_add(r32(c, A0)));
                                let t = c.g[V1][0] as u32;
                                c.g[S0][0] = sx(r32(c, S0).wrapping_add(r32(c, V0)));
                                call_ptr(c, t, 0x0034_e884)?;
                                c.lwc1(12, r32(c, S1).wrapping_add(0x4));
                                c.mov_s(20, 0);
                                c.g[A1][0] = c.g[SP][0];
                                c.g[A2][0] = sx(r32(c, SP).wrapping_add(0x10));
                                c.g[A0][0] = c.g[S0][0];
                                INTERSECT_INFO_EVAL_DERIVATIVE_CALL.call(c, 0x0034_e89c)?;
                                c.lwc1(2, r32(c, S0).wrapping_add(0x58));
                                c.g[A0][0] = sx(r32(c, SP).wrapping_add(0xb0));
                                c.lwc1(1, r32(c, S0).wrapping_add(0x50));
                                c.g[A1][0] = sx(r32(c, SP).wrapping_add(0xb4));
                                c.lwc1(0, r32(c, S0).wrapping_add(0x54));
                                c.neg_s(2, 2);
                                c.neg_s(1, 1);
                                c.sw(r32(c, SP).wrapping_add(0x3c), 0u64);
                                c.neg_s(0, 0);
                                c.g[V1][0] = c.lw(r32(c, GP).wrapping_add(0x2a74));
                                frame.save_fpr(c, 2, 0x38);
                                frame.save_fpr(c, 1, 0x30);
                                frame.save_fpr(c, 0, 0x34);
                                c.lq(2, r32(c, SP).wrapping_add(0x30));
                                c.sq(2, r32(c, SP).wrapping_add(0x20));
                                c.lwc1(0, r32(c, V1).wrapping_add(0x10));
                                c.cvt_s_w(0, 0);
                                c.mul_s(0, 20, 0);
                                c.mfc1(3, 0);
                                c.lqc2(4, r32(c, SP));
                                c.qmtc2(3, 3);
                                c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                                c.sqc2(5, r32(c, SP));
                                c.g[V0][0] = c.lw(r32(c, GP).wrapping_add(0x2a74));
                                c.lwc1(0, r32(c, V0).wrapping_add(0x10));
                                c.cvt_s_w(0, 0);
                                c.mul_s(20, 20, 0);
                                c.mul_s(20, 20, 22);
                                c.mfc1(2, 20);
                                c.lqc2(4, r32(c, SP).wrapping_add(0x10));
                                c.qmtc2(2, 3);
                                c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                                c.sqc2(5, r32(c, SP).wrapping_add(0x10));
                                frame.restore_fpr(c, 2, 0x24);
                                frame.restore_fpr(c, 0, 0x20);
                                frame.restore_fpr(c, 1, 0x28);
                                c.mov_s(12, 2);
                                frame.save_fpr(c, 0, 0x30);
                                frame.save_fpr(c, 1, 0x38);
                                frame.save_fpr(c, 2, 0x34);
                                call_ptr(c, 0x0031_be50, 0x0034_e940)?;
                                frame.restore_fpr(c, 12, 0x38);
                                c.g[A1][0] = sx(r32(c, SP).wrapping_add(0xbc));
                                c.g[A0][0] = sx(r32(c, SP).wrapping_add(0xb8));
                                call_ptr(c, 0x0031_be50, 0x0034_e950)?;
                                frame.restore_fpr(c, 0, 0xb4);
                                c.g[A1][0] = sx(r32(c, S4) << 6);
                                frame.restore_fpr(c, 4, 0xbc);
                                c.neg_s(2, 0);
                                frame.restore_fpr(c, 1, 0xb8);
                                c.mul_s(0, 0, 4);
                                frame.restore_fpr(c, 3, 0xb0);
                                frame.save_fpr(c, 1, 0x50);
                                c.mul_s(2, 2, 1);
                                frame.save_fpr(c, 3, 0x48);
                                frame.save_fpr(c, 0, 0x40);
                                frame.save_fpr(c, 4, 0x54);
                                frame.save_fpr(c, 2, 0x44);
                                c.sw(r32(c, SP).wrapping_add(0x4c), 0u64);
                                c.sw(r32(c, SP).wrapping_add(0x58), 0u64);
                                c.sw(r32(c, SP).wrapping_add(0x5c), 0u64);
                                c.sw(r32(c, SP).wrapping_add(0x60), 0u64);
                                c.sw(r32(c, SP).wrapping_add(0x64), 0u64);
                                frame.save_fpr(c, 21, 0x68);
                                c.sw(r32(c, SP).wrapping_add(0x6c), 0u64);
                                c.sw(r32(c, SP).wrapping_add(0x70), 0u64);
                                c.sw(r32(c, SP).wrapping_add(0x74), 0u64);
                                c.sw(r32(c, SP).wrapping_add(0x78), 0u64);
                                frame.save_fpr(c, 21, 0x7c);
                                c.lqc2(8, r32(c, SP).wrapping_add(0x10));
                                c.lqc2(4, r32(c, FP));
                                c.lqc2(5, r32(c, FP).wrapping_add(0x10));
                                c.lqc2(6, r32(c, FP).wrapping_add(0x20));
                                c.lqc2(7, r32(c, FP).wrapping_add(0x30));
                                c.vu0().mula(0b1111, 4, Src::Bc(8, X));
                                c.vu0().madda(0b1111, 5, Src::Bc(8, Y));
                                c.vu0().madda(0b1111, 6, Src::Bc(8, Z));
                                c.vu0().madd(0b1111, 12, 7, Src::Bc(8, W));
                                c.sqc2(12, r32(c, SP).wrapping_add(0x80));
                                c.g[V1][0] = c.lw(r32(c, S1).wrapping_add(0x44));
                                c.lq(2, r32(c, SP).wrapping_add(0x80));
                                c.g[V1][0] = sx(r32(c, A1).wrapping_add(r32(c, V1)));
                                c.sq(2, r32(c, SP).wrapping_add(0x10));
                                c.sq(2, r32(c, SP).wrapping_add(0x30));
                                c.lqc2(8, r32(c, SP));
                                c.lqc2(4, r32(c, V1));
                                c.lqc2(5, r32(c, V1).wrapping_add(0x10));
                                c.lqc2(6, r32(c, V1).wrapping_add(0x20));
                                c.lqc2(7, r32(c, V1).wrapping_add(0x30));
                                c.vu0().mula(0b1111, 4, Src::Bc(8, X));
                                c.vu0().madda(0b1111, 5, Src::Bc(8, Y));
                                c.vu0().madda(0b1111, 6, Src::Bc(8, Z));
                                c.vu0().madd(0b1111, 12, 7, Src::Bc(8, W));
                                c.sqc2(12, r32(c, SP).wrapping_add(0x30));
                                c.lq(2, r32(c, SP).wrapping_add(0x30));
                                c.g[V1][0] = c.lw(r32(c, S1).wrapping_add(0x44));
                                c.sq(2, r32(c, SP));
                                c.sq(2, r32(c, SP).wrapping_add(0x80));
                                c.g[V1][0] = sx(r32(c, A1).wrapping_add(r32(c, V1)));
                                c.lqc2(8, r32(c, SP).wrapping_add(0x10));
                                c.lqc2(4, r32(c, V1));
                                c.lqc2(5, r32(c, V1).wrapping_add(0x10));
                                c.lqc2(6, r32(c, V1).wrapping_add(0x20));
                                c.lqc2(7, r32(c, V1).wrapping_add(0x30));
                                c.vu0().mula(0b1111, 4, Src::Bc(8, X));
                                c.vu0().madda(0b1111, 5, Src::Bc(8, Y));
                                c.vu0().madda(0b1111, 6, Src::Bc(8, Z));
                                c.vu0().madd(0b1111, 12, 7, Src::Bc(8, W));
                                c.sqc2(12, r32(c, SP).wrapping_add(0x30));
                                c.lq(2, r32(c, SP).wrapping_add(0x30));
                                c.sq(2, r32(c, SP).wrapping_add(0x10));
                                c.sq(2, r32(c, SP).wrapping_add(0x80));
                                c.g[V1][0] = c.lw(r32(c, S2));
                                if (c.g[V1][0] as i64) < 0 {
                                    c.g[V0][0] = c.lw(r32(c, S1).wrapping_add(0x4c));
                                    break 'b_34eb28;
                                } else {
                                    c.cycles += 48;
                                    c.g[A0][0] = c.lw(r32(c, S1).wrapping_add(0x44));
                                    c.g[V1][0] = sx(r32(c, A1).wrapping_add(r32(c, A0)));
                                    c.lq(2, r32(c, V1).wrapping_add(0x30));
                                    c.sq(2, r32(c, SP).wrapping_add(0x30));
                                    c.g[V1][0] = c.lw(r32(c, S2));
                                    c.g[V1][0] = sx(r32(c, V1) << 6);
                                    c.g[V1][0] = sx(r32(c, V1).wrapping_add(r32(c, A0)));
                                    c.lq(2, r32(c, V1).wrapping_add(0x30));
                                    c.sq(2, r32(c, SP).wrapping_add(0x90));
                                    c.lqc2(3, r32(c, SP).wrapping_add(0x30));
                                    c.lqc2(4, r32(c, SP).wrapping_add(0x90));
                                    c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
                                    c.sqc2(5, r32(c, SP).wrapping_add(0xa0));
                                    c.lq(3, r32(c, SP).wrapping_add(0xa0));
                                    c.g[A0][0] = c.lw(r32(c, S1).wrapping_add(0x4c));
                                    c.sq(3, r32(c, SP).wrapping_add(0x80));
                                    c.g[V0][0] = c.lw(r32(c, S2));
                                    c.g[V0][0] = sx(r32(c, V0) << 5);
                                    c.g[V0][0] = sx(r32(c, V0).wrapping_add(r32(c, A0)));
                                    c.lqc2(3, r32(c, SP).wrapping_add(0x10));
                                    c.lqc2(4, r32(c, V0).wrapping_add(0x10));
                                    c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                                    c.sqc2(5, r32(c, SP).wrapping_add(0x10));
                                    c.g[A0][0] = c.lw(r32(c, S2));
                                    c.g[V0][0] = c.lw(r32(c, S1).wrapping_add(0x4c));
                                    c.g[A0][0] = sx(r32(c, A0) << 5);
                                    c.g[V0][0] = sx(r32(c, A0).wrapping_add(r32(c, V0)));
                                    c.lqc2(4, r32(c, SP).wrapping_add(0x80));
                                    c.lqc2(5, r32(c, V0).wrapping_add(0x10));
                                    c.vu0().opmula(4, 5);
                                    c.vu0().opmsub(6, 5, 4);
                                    c.vu0().sub(0b0001, 6, 6, Src::Vec(6));
                                    c.sqc2(6, r32(c, SP).wrapping_add(0xa0));
                                    c.g[V0][0] = c.lw(r32(c, S1).wrapping_add(0x4c));
                                    c.lq(3, r32(c, SP).wrapping_add(0xa0));
                                    c.g[A0][0] = sx(r32(c, A0).wrapping_add(r32(c, V0)));
                                    c.sq(3, r32(c, SP).wrapping_add(0x90));
                                    c.lqc2(3, r32(c, A0));
                                    c.lqc2(4, r32(c, SP).wrapping_add(0x90));
                                    c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                                    c.sqc2(5, r32(c, SP).wrapping_add(0xa0));
                                    c.lq(2, r32(c, SP).wrapping_add(0xa0));
                                    c.sq(2, r32(c, SP).wrapping_add(0x30));
                                    c.lqc2(3, r32(c, SP));
                                    c.lqc2(4, r32(c, SP).wrapping_add(0x30));
                                    c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                                    c.sqc2(5, r32(c, SP));
                                    c.g[V0][0] = c.lw(r32(c, S1).wrapping_add(0x4c));
                                    break 'b_34eb28;
                                }
                            }
                            c.cycles += 9;
                            c.lq(4, r32(c, SP));
                            c.g[V0][0] = sx(r32(c, S3).wrapping_add(r32(c, V0)));
                            c.sq(4, r32(c, V0));
                            c.g[V1][0] = c.lw(r32(c, S1).wrapping_add(0x4c));
                            c.g[V1][0] = sx(r32(c, S3).wrapping_add(r32(c, V1)));
                            c.lqc2(3, r32(c, V1).wrapping_add(0x10));
                            c.lqc2(4, r32(c, SP).wrapping_add(0x10));
                            c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                            c.sqc2(5, r32(c, V1).wrapping_add(0x10));
                            break 'b_34eb4c;
                        }
                    }
                    c.cycles += 5;
                    c.g[V0][0] = c.lw(r32(c, S5).wrapping_add(0x4));
                    c.g[S4][0] = sx(r32(c, S4).wrapping_add(0x1));
                    c.g[V0][0] = ((c.g[S4][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[S2][0] = sx(r32(c, S2).wrapping_add(0x10));
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x0034_e830);
                        }
                        continue 'l_34e830;
                    } else {
                        break 'b_34eb60;
                    }
                }
            }
        }
        c.cycles += 16;
        c.sw(r32(c, S1).wrapping_add(0x10), 0u64);
        frame.restore(c, S0, 0x150);
        frame.restore(c, S1, 0x140);
        frame.restore(c, S2, 0x130);
        frame.restore(c, S3, 0x120);
        frame.restore(c, S4, 0x110);
        frame.restore(c, S5, 0x100);
        frame.restore(c, S6, 0xf0);
        frame.restore(c, S7, 0xe0);
        frame.restore(c, FP, 0xd0);
        frame.restore_ra(c, 0xc0);
        frame.restore_fpr(c, 22, 0x170);
        frame.restore_fpr(c, 21, 0x168);
        frame.restore_fpr(c, 20, 0x160);
        frame.close(c);
        Ok(())
    })
}

/// `void AnimObject_v42(AnimObject* self, Body* body)` (0x34e698): update the
/// intersect info and, for a body bound to a bone, add the bone's velocity
/// (position delta plus angular x offset) and angular velocity to the body.
pub fn anim_object_v42(c: &mut Cpu) {
    const ANIM_OBJECT_COMPUTE_NODE_VELOCITIES: Callee = Callee {
        addr: 0x0034e798,
        f: ee::s11::f_0034e798,
    };
    const ANIM_OBJECT_GET_NODE_POSITION: Callee = Callee {
        addr: 0x0034e600,
        f: ee::s11::f_0034e600,
    };
    const MOD_OBJ_V42: Callee = Callee {
        addr: 0x00356ae0,
        f: ee::s11::f_00356ae0,
    };
    guest(c, |c| {
        'b_34e780: {
            c.cycles += 12;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xa0));
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x90));
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x70));
            c.g[S0][0] = c.g[A1][0];
            c.g[S2][0] = c.g[A0][0];
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x80));
            c.sd((c.g[SP][0] as u32).wrapping_add(0x60), c.g[RA][0]);
            c.g[A0][0] = sx((c.g[S2][0] as u32).wrapping_add(0x14));
            MOD_OBJ_V42.call(c, 0x0034e6bc)?;
            c.g[S1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x5c));
            if (c.g[S1][0] as i64) < 0 {
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x90));
                break 'b_34e780;
            } else {
                'b_34e6e0: {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x10));
                    if c.g[V0][0] == 0u64 {
                        c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x50));
                        break 'b_34e6e0;
                    } else {
                        c.cycles += 3;
                        c.g[A0][0] = c.g[S2][0];
                        ANIM_OBJECT_COMPUTE_NODE_VELOCITIES.call(c, 0x0034e6dc)?;
                        c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x50));
                        break 'b_34e6e0;
                    }
                }
                c.cycles += 40;
                c.g[A0][0] = c.g[S2][0];
                c.g[A2][0] = c.g[S1][0];
                c.g[A3][0] = c.g[SP][0];
                ANIM_OBJECT_GET_NODE_POSITION.call(c, 0x0034e6f0)?;
                c.lqc2(3, c.g[S0][0] as u32);
                c.lqc2(4, c.g[SP][0] as u32);
                c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
                c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x20));
                c.g[A1][0] = sx((c.g[S1][0] as u32) << 5);
                c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x20));
                c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x4c));
                c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x10));
                c.g[V1][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[V1][0] as u32));
                c.lq(2, (c.g[V1][0] as u32).wrapping_add(0x10));
                c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x20));
                c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0x10));
                c.lqc2(5, (c.g[V1][0] as u32).wrapping_add(0x10));
                c.vu0().opmula(4, 5);
                c.vu0().opmsub(6, 5, 4);
                c.vu0().sub(0b0001, 6, 6, Src::Vec(6));
                c.sqc2(6, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x4c));
                c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x40));
                c.lqc2(3, c.g[A1][0] as u32);
                c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0x40));
                c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x30));
                c.lqc2(3, (c.g[S0][0] as u32).wrapping_add(0x20));
                c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0x30));
                c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                c.sqc2(5, (c.g[S0][0] as u32).wrapping_add(0x20));
                c.lqc2(3, (c.g[S0][0] as u32).wrapping_add(0x30));
                c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0x20));
                c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                c.sqc2(5, (c.g[S0][0] as u32).wrapping_add(0x30));
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x90));
                break 'b_34e780;
            }
        }
        c.cycles += 5;
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x60));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xa0));
        c.pc = t;
        Ok(())
    });
}

/// `Floating_ctor_2(self, int, Stream* s)` (0x34ed88): the second floating
/// node constructor, the same node without the spring setup. Builds the
/// `ModObj` (`ModObj_ctor_2`), sets the vtable (0x48f858) and clears the part
/// pointer (+0x78), reads one word from the stream and bounds the node when
/// it is set (`Floating_AllocBoundBox`), then reads the per-mesh frames and
/// ORs flag bit 0 into the halfword at +0x12. Returns `self`.
pub fn floating_ctor_2_2(c: &mut Cpu) {
    guest(c, |c| -> Flow {
        'b_34edec: {
            c.cycles += 22;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x50));
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x40));
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x30));
            c.g[S0][0] = c.g[A2][0];
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x20));
            c.sd((c.g[SP][0] as u32).wrapping_add(0x10), c.g[RA][0]);
            c.g[RA][0] = sx(0x0034eda8);
            c.g[S1][0] = c.g[A0][0];
            Callee {
                addr: 0x003552d8,
                f: ee::s11::ModObj_ctor_2,
            }
            .call(c, 0x0034eda8)?;
            c.g[V1][0] = 0x490000;
            c.sw((c.g[S1][0] as u32).wrapping_add(0x78), 0u64);
            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x7a8));
            c.g[A1][0] = c.g[SP][0];
            c.sw((c.g[S1][0] as u32).wrapping_add(0xc), c.g[V1][0]);
            c.g[A2][0] = 0x4;
            c.g[V0][0] = c.lw(c.g[S0][0] as u32);
            c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x10));
            c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x14));
            let t = c.g[V1][0] as u32;
            c.g[RA][0] = sx(0x0034edd4);
            c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
            call_ptr(c, t, 0x0034edd4)?;
            c.g[V0][0] = c.lw(c.g[SP][0] as u32);
            if c.g[V0][0] == 0u64 {
                c.g[V1][0] = c.lw(c.g[S0][0] as u32);
                break 'b_34edec;
            } else {
                c.cycles += 3;
                c.g[RA][0] = sx(0x0034ede8);
                c.g[A0][0] = c.g[S1][0];
                Callee {
                    addr: 0x0034eeb8,
                    f: ee::s11::Floating_AllocBoundBox,
                }
                .call(c, 0x0034ede8)?;
                c.g[V1][0] = c.lw(c.g[S0][0] as u32);
                break 'b_34edec;
            }
        }
        'b_34ee38: {
            c.cycles += 18;
            c.g[A1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x2c));
            c.g[A2][0] = 0x48;
            c.g[S2][0] = sx((c.g[S1][0] as u32).wrapping_add(0x74));
            c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x10));
            c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x14));
            let t = c.g[V0][0] as u32;
            c.g[RA][0] = sx(0x0034ee08);
            c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
            call_ptr(c, t, 0x0034ee08)?;
            c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x18));
            c.g[A1][0] = 0x490000;
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1780));
            c.g[A2][0] = 0x20000000;
            c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x80));
            c.g[A3][0] = 0u64;
            c.g[S0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4));
            c.g[RA][0] = sx(0x0034ee2c);
            c.g[A0][0] = sx((c.g[S0][0] as u32) << 6);
            call_ptr(c, 0x00317e30, 0x0034ee2c)?;
            let t = c.g[S0][0] == 0u64;
            c.g[V1][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x1));
            if t {
                break 'b_34ee38;
            } else {
                c.cycles += 1;
                c.g[A0][0] = 0xffffffffffffffff;
                break 'b_34ee38;
            }
        }
        c.cycles += 11;
        c.sw(c.g[S2][0] as u32, c.g[V0][0]);
        c.g[V0][0] = c.g[S1][0];
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.g[V1][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0x12));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[V1][0] = c.g[V1][0] | 0x1;
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x10));
        c.sh((c.g[S1][0] as u32).wrapping_add(0x12), c.g[V1][0]);
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x30));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
        c.pc = t;
        return Ok(());
    });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::fakes::machine;
    use crate::difftest::fakes::vtable;

    use crate::difftest::fakes::*;

    use crate::difftest::DATA;

    pub(crate) use crate::game::wscript::wscriptman::tests::load;

    use ssx3_ee as ee;

    #[test]
    fn anim_object_get_node_position_matches() {
        covered(
            ssx3_ee::s11::f_0034e600,
            anim_object_get_node_position,
            200,
            &|c, seed| {
                let mut r = machine(c, seed, 22, 2);
                let obj = ptr(&mut r);
                c.g[A0][0] = obj as u64;
                let node = r.next_u32();
                let selected = if r.next_u32() % 2 == 0 {
                    node
                } else {
                    r.next_u32()
                };
                c.bus.write32(obj + 0x2c, selected);
                c.g[A1][0] = node as u64;
                c.g[A2][0] = ptr(&mut r) as u64;
                c.g[A3][0] = ptr(&mut r) as u64;
                let vt = vtable(c, &mut r, &[0xe8, 0x108]);
                c.bus.write32(obj + 0x20, vt);
            },
        );
    }

    /// A block from the test heap (`alloc_ready` must have run first).
    pub(crate) fn heap_block(c: &mut Cpu, size: u32) -> u32 {
        const MEM_HEAP: u32 = 0x004f_f250;
        load(
            c,
            0x0032_0058,
            ssx3_ee::s10::f_00320058,
            &[MEM_HEAP as u64, 16, size as u64],
        ) as u32
    }

    pub(crate) fn fb(x: f32) -> u32 {
        x.to_bits()
    }

    use crate::difftest::fakes;

    pub(crate) use crate::game::ai::rider::tests::w32_2 as w32;
    pub(crate) use crate::game::world::worldview::tests::oc410_machine;
    pub(crate) use crate::game::world::worldview::tests::oc410_out;

    pub(crate) use crate::game::ai::ai::tests::oc414_env;

    /// `AnimObject_ComputeNodeVelocities`: per-bone velocity from the
    /// animation derivative, with and without a parent bone.
    #[test]
    fn anim_object_compute_node_velocities_matches() {
        const THIS: u32 = DATA + 0x1000;
        const NODE_PTR: u32 = DATA + 0x1400;
        const INFO: u32 = DATA + 0x1500;
        const ENTRIES: u32 = DATA + 0x1600;
        const MATS: u32 = DATA + 0x4000;
        const NODES: u32 = DATA + 0x5000;
        const DELTAS: u32 = DATA + 0x6000;
        const APP: u32 = DATA + 0x7000;
        const GP: u32 = crate::difftest::GAME_GP;
        check(
            ee::s11::f_0034e798__generated,
            anim_object_compute_node_velocities,
            300,
            &|c, seed| {
                let mut r = oc410_machine(c, seed, 0x0034_e798, 6);
                c.pc = 0x0034_e798;
                c.g[A0][0] = THIS as u64;
                c.bus.write16(THIS + 0x26, (seed % 2) as u16);
                w32(c, THIS + 4, r.edge_f32());
                // `this + 0x14` is the animation object (list node at +0x18).
                w32(c, THIS + 0x14 + 0x18, NODE_PTR);
                w32(c, NODE_PTR + 0x80, INFO);
                let bones = (seed / 2) % 4;
                w32(c, INFO + 4, bones);
                w32(c, INFO + 8, ENTRIES);
                for i in 0..3u32 {
                    let parent = if i == 0 || r.next_u32() % 3 == 0 {
                        0xffff_ffff
                    } else {
                        r.next_u32() % i
                    };
                    w32(c, ENTRIES + 0x10 * i, parent);
                    w32(c, ENTRIES + 0x10 * i + 8, (r.next_u32() % 4 != 0) as u32);
                }
                w32(c, THIS + 0x44, MATS);
                w32(c, THIS + 0x48, NODES);
                w32(c, THIS + 0x4c, DELTAS);
                for k in 0..0x30 {
                    w32(c, MATS + 4 * k, r.edge_f32());
                    w32(c, DELTAS + 4 * k, r.edge_f32());
                }
                for k in 0..0x9c {
                    w32(c, NODES + 4 * k, r.edge_f32());
                }
                let vt = fakes::vtable(c, &mut r, &[0x198, 0x1a8]);
                w32(c, THIS + 0x20, vt);
                w32(c, GP.wrapping_add(0x2a74), APP);
                w32(c, APP + 0x10, r.next_u32() % 100);
                w32(c, GP.wrapping_sub(0x2aa4), r.edge_f32());
                crate::difftest::put_vec(
                    c,
                    0x004f_f120,
                    [r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32()],
                );
                for k in 0..8 {
                    w32(c, oc410_out(33) + 4 * k, r.edge_f32());
                }
                w32(c, oc410_out(34), r.edge_f32());
                w32(c, oc410_out(34) + 4, r.edge_f32());
            },
        );
    }

    /// `AnimObject_v42`: a body without a bone (early out) and with bones,
    /// the anim object with and without a mesh velocity pass.
    #[test]
    fn anim_object_v42_matches() {
        check(
            ee::s11::f_0034e698__generated,
            anim_object_v42,
            48,
            &|c, seed| {
                let mut r = machine(c, seed, 0x34e698, 0);
                oc414_env(c);
                c.pc = 0x0034_e698;
                let this = DATA + 0x100;
                let body = DATA + 0x400;
                let bone = [-1i32, 0, 1, 2][(seed % 4) as usize];
                c.bus.write32(this + 0x10, (seed / 4 % 2) as u32);
                c.bus.write32(this + 0x4c, DATA + 0x800);
                c.bus.write32(body + 0x5c, bone as u32);
                c.bus.write32(body + 0x50, DATA + 0x600);
                for k in 0..0x60u32 {
                    c.bus.write32(DATA + 0x800 + 4 * k, r.f32(10.0));
                }
                for k in 0..0x20u32 {
                    c.bus.write32(body + 4 * k, r.f32(10.0));
                }
                c.g[A0][0] = sx(this);
                c.g[A1][0] = sx(body);
            },
        );
    }

    use crate::difftest::Rng;
    use crate::difftest::SP as TEST_SP;

    pub(crate) use crate::game::object::flexrailnode::tests::FIX;

    pub(crate) use crate::game::object::flexrailnode::tests::oc687_gate;
    pub(crate) use crate::game::object::flexrailnode::tests::oc687_install_fakes;

    /// A vtable at `vt` whose slot at `off` calls fake method number `n`
    /// (`{delta, fn}`: the receiver is moved by the random delta).
    pub(crate) fn oc687_vslot(c: &mut Cpu, r: &mut Rng, vt: u32, off: u32, n: u32) {
        let delta = (r.next_u32() as i16 as i32 & !3) as u32;
        c.bus.write16(vt + off, delta as u16);
        c.bus.write32(vt + off + 4, fakes::FAKE + 0x10 * n);
    }

    /// A replay stream at `st` whose vtable has two read methods (+0x10
    /// `read(buf, n)`, +0x18 `readReplayInstance()`).
    pub(crate) fn oc687_stream(c: &mut Cpu, r: &mut Rng, st: u32) {
        let vt = st + 0x100;
        c.bus.write32(st, vt);
        oc687_vslot(c, r, vt, 0x10, 0);
        oc687_vslot(c, r, vt, 0x18, 1);
    }

    /// A zero or non-zero word at `addr` (`nonzero` of the seed's choice).
    pub(crate) fn oc687_flag(c: &mut Cpu, r: &mut Rng, addr: u32, nonzero: bool) {
        let v = if nonzero { r.next_u32() | 1 } else { 0 };
        c.bus.write32(addr, v);
    }

    /// `Floating_ctor_2` with the real `ModObj_ctor_2`: the bound-box word the
    /// first read stores (zero: no `AllocBoundBox`), and the mesh count.
    #[test]
    fn floating_ctor_2_matches() {
        oc687_install_fakes();
        fakes::covered(
            ee::s11::f_0034ed88__generated,
            floating_ctor_2_2,
            200,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x34_ed88, 10);
                oc687_gate(c);
                c.pc = 0x0034_ed88;
                let (me, st, model, info) = (FIX, FIX + 0x1000, FIX + 0x1400, FIX + 0x1500);
                oc687_stream(c, &mut r, st);
                c.bus.write32(me + 0x18, model);
                c.bus.write32(model + 0x80, info);
                c.bus
                    .write32(info + 4, [0, 1, 3, 0x40][(seed % 4) as usize]);
                oc687_flag(c, &mut r, TEST_SP - 0x50, seed % 2 == 0);
                oc687_flag(c, &mut r, TEST_SP - 0x90, seed % 3 != 0);
                c.g[A0][0] = me as u64;
                c.g[A2][0] = st as u64;
            },
        );
    }
}
