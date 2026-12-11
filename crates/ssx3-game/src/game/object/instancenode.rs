//! `src/object/instancenode.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;
use crate::abi::r32;
use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;
use crate::call::tail_wrapper;
use crate::call::Flow;
use crate::call::Frame;
use crate::call::Target;
use crate::events::deliver_event_here;
use crate::events::event_due;
pub(crate) use crate::game::be::beintplayer::lh;
pub(crate) use crate::game::fe::feasyncfile::lw_3 as lw;
pub(crate) use crate::game::fe::ovtemplatepausemenu::p as p_2;
use crate::guest::Addr;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::vu0::Src;
use ssx3_ee_rt::vu0::W;
use ssx3_ee_rt::vu0::Y;
use ssx3_ee_rt::vu0::Z;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x0034_fe28,
        world_obj_replace_with_dead_node,
        "WorldObj_ReplaceWithDeadNode",
    ),
    (
        0x0035_0698,
        instance_has_anim_nodes,
        "Instance_HasAnimNodes",
    ),
    (
        0x0034_fed8,
        instance_get_node_matrix,
        "Instance_GetNodeMatrix",
    ),
    (0x0034_fd90, world_obj_kill, "WorldObj_Kill"),
    (0x0035_0570, world_obj_get_bound_box, "WorldObj_GetBoundBox"),
    (
        0x0035_0288,
        world_obj_build_matrices_2,
        "WorldObj_BuildMatrices",
    ),
    (
        0x0034_fe00,
        oc436_mod_obj_run_script_event_19b8,
        "ModObj_RunScriptEvent19b8",
    ),
    (
        0x0034_fca0,
        world_obj_run_instance_script_1a78,
        "WorldObj_RunInstanceScript1a78",
    ),
    (
        0x0034_fce0,
        world_obj_run_update_script,
        "WorldObj_RunUpdateScript",
    ),
];

// ---------------------------------------------------------------------------
// Callees and field offsets.

pub(crate) mod callee {}

/// `bool Instance_HasAnimNodes(Instance* self)` (0x350698): true when any of
/// the anim-nodes list's entries (`+0x80`, count `+4`, entries `+8`, stride
/// 0x10) has a non-zero field at `+8`.
pub fn instance_has_anim_nodes(c: &mut Cpu) {
    c.cycles += 5;
    c.g[V0][0] = Addr(abi::arg(c, 0)).off(0x80).lw(c);
    c.g[A0][0] = 0;
    c.g[A1][0] = Addr(r32(c, V0)).off(4).lw(c);
    let none = (c.g[A1][0] as i64) <= 0;
    c.g[V1][0] = Addr(r32(c, V0)).off(8).lw(c);
    if none {
        c.cycles += 2;
        c.g[V0][0] = 0;
        abi::ret(c);
        return;
    }
    c.cycles += 1;
    loop {
        c.cycles += 3;
        c.g[V0][0] = Addr(r32(c, V1)).off(8).lw(c);
        let empty = c.g[V0][0] == 0;
        c.g[A0][0] = sx(r32(c, A0).wrapping_add(1));
        if !empty {
            c.cycles += 2;
            let ra = r32(c, RA);
            c.g[V0][0] = 1;
            c.pc = ra;
            return;
        }
        c.cycles += 3;
        c.g[V0][0] = ((c.g[A0][0] as i64) < (c.g[A1][0] as i64)) as u64;
        let more = c.g[V0][0] != 0;
        c.g[V1][0] = sx(r32(c, V1).wrapping_add(0x10));
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x0035_06b0);
        }
    }
    c.cycles += 2;
    let ra = r32(c, RA);
    c.g[V0][0] = 0;
    c.pc = ra;
}

// ---------------------------------------------------------------------------
// Process nodes.

/// `WorldObj_ReplaceWithDeadNode(WorldObj* self)` (0x34fe28): tell the node
/// dtor (vtable slot 1) to release, allocate a 0x1c-byte dead node named
/// `D_0048E738` and construct it with the object's node index.
pub fn world_obj_replace_with_dead_node(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 6;
        let frame = Frame::open(c, 0x20);
        let this = c.g[A0][0];
        c.g[A2][0] = this;
        frame.save_ra(c, 0);
        frame.save(c, S0, 0x10);
        let null = c.g[A2][0] == 0;
        c.g[S0][0] = lw(c, p_2(this as u32, 0x18));
        if !null {
            c.cycles += 6;
            c.g[V0][0] = lw(c, p_2(this as u32, 0xc));
            c.g[A1][0] = 3;
            c.g[A0][0] = lh(c, p_2(c.g[V0][0] as u32, 8));
            c.g[V1][0] = lw(c, p_2(c.g[V0][0] as u32, 0xc));
            let target = c.g[V1][0] as u32;
            c.g[A0][0] = sx((this as u32).wrapping_add(c.g[A0][0] as u32));
            call_ptr(c, target, 0x0034_fe58)?;
        }
        c.cycles += 13;
        c.g[A1][0] = 0x0049_0000;
        c.g[A0][0] = 0x1c;
        c.g[A1][0] = 0x0048_e738;
        c.g[A2][0] = 0x2000_0000;
        c.g[A3][0] = 0;
        call_ptr(c, 0x0031_7d70, 0x0034_fe70)?;
        c.g[A1][0] = c.g[S0][0];
        c.g[A0][0] = c.g[V0][0];
        call_ptr(c, 0x0035_06d8, 0x0034_fe7c)?;
        frame.restore(c, S0, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

pub(crate) mod inode {

    pub const OWNER: u32 = 0xc;

    pub const WORLD: u32 = 0x10;

    pub const SKELETON: u32 = 0x80;

    pub const SCALE: u32 = 0x84;

    /// Skeleton: node table (0x10-byte entries `{ int parent; ...; Mat*
    /// local at +0xc }`).
    pub const NODES: u32 = 0x8;

    /// Owner v-table slots: `HasNodeMatrix(node)`, `GetNodeMatrix(node)`,
    /// `GetWorldMatrix()`.
    pub const VT_HAS_NODE: u32 = 0xd0;

    pub const VT_NODE_MATRIX: u32 = 0xe8;

    pub const VT_WORLD: u32 = 0xc0;
}

// ---------------------------------------------------------------------------
// Instance_GetNodeMatrix

/// Copy a 4x4 matrix through vf1-vf4 (`lqc2` all four rows, then `sqc2`).
pub(crate) fn vu0_copy_matrix(c: &mut Cpu, from: u32, to: u32) {
    for i in 0..4u32 {
        c.lqc2(1 + i as usize, from.wrapping_add(0x10 * i));
    }
    for i in 0..4u32 {
        c.sqc2(1 + i as usize, to.wrapping_add(0x10 * i));
    }
}

/// `out = b * a` row by row on VU0 (vf4-vf7 = a, vf8-vf11 = b, result in
/// vf12-vf15): each row of b combines a's rows by its x, y, z, w.
pub(crate) fn vu0_mul_matrix(c: &mut Cpu, a: u32, b: u32, out: u32) {
    use ssx3_ee_rt::vu0::{Src, W, X, Y, Z};
    for i in 0..4u32 {
        c.lqc2(4 + i as usize, a.wrapping_add(0x10 * i));
    }
    for i in 0..4u32 {
        c.lqc2(8 + i as usize, b.wrapping_add(0x10 * i));
    }
    for i in 0..4u8 {
        c.vu0().mula(0b1111, 4, Src::Bc(8 + i, X));
        c.vu0().madda(0b1111, 5, Src::Bc(8 + i, Y));
        c.vu0().madda(0b1111, 6, Src::Bc(8 + i, Z));
        c.vu0().madd(0b1111, 12 + i, 7, Src::Bc(8 + i, W));
    }
    for i in 0..4u32 {
        c.sqc2(12 + i as usize, out.wrapping_add(0x10 * i));
    }
}

/// Virtual call on the owner in a1 (v-table in v1): `{ i16 delta; fn }` at
/// `vt + slot`.
pub(crate) fn owner_vcall(c: &mut Cpu, slot: u32, ret: u32) -> Flow {
    let vt = r32(c, V1);
    c.g[A0][0] = c.lh(vt.wrapping_add(slot));
    c.g[V0][0] = c.lw(vt.wrapping_add(slot + 4));
    let f = r32(c, V0);
    c.g[A0][0] = sx(r32(c, A1).wrapping_add(c.g[A0][0] as u32));
    call_ptr(c, f, ret)
}

/// `void Instance_GetNodeMatrix(Instance* inst, int node, Mat4* out)`
/// (0x34fed8): the world matrix of one skeleton node. An instance with an
/// owner object asks it (the owner's own node matrix when it has one, else
/// its world matrix stands in for the instance's). For node -1 the result
/// is the world matrix; otherwise the node's local matrices are chained up
/// to the root (translations scaled by the instance scale) and then
/// multiplied by the world matrix.
pub fn instance_get_node_matrix(c: &mut Cpu) {
    guest(c, |c| {
        use inode::*;
        c.cycles += 13;
        let frame = Frame::open(c, 0x160);
        frame.save(c, S0, 0x150);
        frame.save(c, S1, 0x140);
        frame.save(c, S2, 0x130);
        frame.save(c, S3, 0x120);
        frame.save_ra(c, 0x110);
        c.g[S0][0] = c.g[A1][0];
        c.g[S1][0] = c.g[A0][0];
        c.g[S2][0] = c.g[A2][0];
        let inst = r32(c, S1);
        let out = r32(c, S2);
        c.g[T1][0] = sx(inst.wrapping_add(WORLD));
        c.g[A1][0] = c.lw(inst.wrapping_add(OWNER));
        c.g[S3][0] = c.lw(inst.wrapping_add(SKELETON));
        if c.g[A1][0] != 0 {
            c.cycles += 3;
            c.g[V0][0] = u64::MAX;
            let world_only = c.g[S0][0] == c.g[V0][0];
            c.g[V1][0] = c.lw(r32(c, A1).wrapping_add(OWNER));
            if !world_only {
                c.cycles += 6;
                owner_vcall(c, VT_HAS_NODE, 0x0034_ff28)?;
                let has = c.g[V0][0] != 0;
                c.g[A1][0] = c.g[S0][0];
                if has {
                    // The owner's own node matrix.
                    c.cycles += 16;
                    c.g[A2][0] = c.lw(inst.wrapping_add(OWNER));
                    let owner = r32(c, A2);
                    c.g[V1][0] = c.lw(owner.wrapping_add(OWNER));
                    let vt = r32(c, V1);
                    c.g[A0][0] = c.lh(vt.wrapping_add(VT_NODE_MATRIX));
                    c.g[V0][0] = c.lw(vt.wrapping_add(VT_NODE_MATRIX + 4));
                    let f = r32(c, V0);
                    c.g[A0][0] = sx(owner.wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, f, 0x0034_ff48)?;
                    vu0_copy_matrix(c, r32(c, V0), out);
                    frame.restore(c, S0, 0x150);
                    return node_matrix_epilogue(c, frame);
                }
                c.cycles += 2;
                c.g[A1][0] = c.lw(inst.wrapping_add(OWNER));
                c.g[V1][0] = c.lw(r32(c, A1).wrapping_add(OWNER));
            }
            c.cycles += 5;
            owner_vcall(c, VT_WORLD, 0x0034_ff88)?;
            c.g[T1][0] = c.g[V0][0];
        }

        c.cycles += 2;
        c.g[T0][0] = c.lw(r32(c, S3).wrapping_add(NODES));
        if (c.g[S0][0] as i64) < 0 {
            c.cycles += 9;
            vu0_copy_matrix(c, r32(c, T1), out);
            frame.restore(c, S0, 0x150);
            return node_matrix_epilogue(c, frame);
        }

        // Start from the node's local matrix with its translation scaled by
        // (s, s, s, 1).
        let s = sp(c);
        c.cycles += 43;
        c.lwc1(0, inst.wrapping_add(SCALE));
        c.g[V1][0] = sx((c.g[S0][0] as u32) << 4);
        c.g[AT][0] = 0x3f80_0000;
        c.mtc1(AT, 1);
        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[T0][0] as u32));
        c.swc1(0, s.wrapping_add(0x8));
        c.swc1(1, s.wrapping_add(0xc));
        c.swc1(0, s);
        c.swc1(0, s.wrapping_add(0x4));
        let node = r32(c, V1);
        c.g[V0][0] = c.lw(node.wrapping_add(0xc));
        vu0_copy_matrix(c, r32(c, V0), out);
        c.lq(V0, out.wrapping_add(0x30));
        c.g[T3][0] = sx(s.wrapping_add(0x50));
        c.lwc1(0, s);
        c.sq(V0, s.wrapping_add(0x20));
        c.g[A0][0] = u64::MAX;
        c.lwc1(4, s.wrapping_add(0x4));
        c.lwc1(1, s.wrapping_add(0x20));
        c.lwc1(2, s.wrapping_add(0x24));
        c.mul_s(1, 1, 0);
        c.lwc1(3, s.wrapping_add(0x28));
        c.mul_s(2, 2, 4);
        c.lwc1(5, s.wrapping_add(0x8));
        c.lwc1(0, s.wrapping_add(0x2c));
        c.lwc1(4, s.wrapping_add(0xc));
        c.mul_s(3, 3, 5);
        c.swc1(1, s.wrapping_add(0x10));
        c.mul_s(0, 0, 4);
        c.swc1(2, s.wrapping_add(0x14));
        c.swc1(3, s.wrapping_add(0x18));
        c.swc1(0, s.wrapping_add(0x1c));
        c.lq(V0, s.wrapping_add(0x10));
        c.sq(V0, out.wrapping_add(0x30));
        c.g[S0][0] = c.lw(node);
        let root = c.g[S0][0] == c.g[A0][0];
        c.g[T5][0] = sx(s.wrapping_add(0x10));
        if !root {
            // Chain the parents: out = out * parent (scaled translation).
            c.cycles += 6;
            c.g[A3][0] = sx(s.wrapping_add(0x30));
            c.g[A2][0] = sx(s.wrapping_add(0xd0));
            c.g[T2][0] = sx(s.wrapping_add(0x70));
            c.g[T4][0] = u64::MAX;
            c.g[A1][0] = sx((c.g[S0][0] as u32) << 4);
            loop {
                c.cycles += 78;
                c.lwc1(6, s);
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[T0][0] as u32));
                c.lwc1(7, s.wrapping_add(0x4));
                c.g[A0][0] = c.lw(r32(c, A1).wrapping_add(0xc));
                let m = r32(c, A0);
                c.lwc1(5, s.wrapping_add(0x8));
                c.lq(V1, m);
                c.lwc1(4, s.wrapping_add(0xc));
                c.sq(V1, s.wrapping_add(0xb0));
                c.sq(V1, s.wrapping_add(0x70));
                c.lq(V0, m.wrapping_add(0x10));
                c.sq(V0, s.wrapping_add(0xb0));
                c.sq(V0, s.wrapping_add(0x80));
                c.lq(V1, m.wrapping_add(0x20));
                c.sq(V1, s.wrapping_add(0xb0));
                c.sq(V1, s.wrapping_add(0x90));
                c.lq(V0, m.wrapping_add(0x30));
                c.sq(V0, s.wrapping_add(0xc0));
                c.lwc1(1, s.wrapping_add(0xc0));
                c.lwc1(2, s.wrapping_add(0xc4));
                c.lwc1(3, s.wrapping_add(0xc8));
                c.mul_s(1, 1, 6);
                c.lwc1(0, s.wrapping_add(0xcc));
                c.mul_s(2, 2, 7);
                c.mul_s(3, 3, 5);
                c.mul_s(0, 0, 4);
                c.swc1(1, s.wrapping_add(0xb0));
                c.swc1(2, s.wrapping_add(0xb4));
                c.swc1(3, s.wrapping_add(0xb8));
                c.swc1(0, s.wrapping_add(0xbc));
                c.lq(V0, s.wrapping_add(0xb0));
                c.sq(V0, s.wrapping_add(0xa0));
                vu0_mul_matrix(c, s.wrapping_add(0x70), out, s.wrapping_add(0xd0));
                vu0_copy_matrix(c, s.wrapping_add(0xd0), s.wrapping_add(0x30));
                vu0_copy_matrix(c, s.wrapping_add(0x30), out);
                c.g[S0][0] = c.lw(r32(c, A1));
                c.g[A1][0] = sx((c.g[S0][0] as u32) << 4);
                if c.g[S0][0] == c.g[T4][0] {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x0035_0058);
                }
            }
        }
        // out = out * world.
        c.cycles += 47;
        c.g[V0][0] = c.g[T5][0];
        vu0_mul_matrix(c, r32(c, T1), out, s.wrapping_add(0x50));
        vu0_copy_matrix(c, s.wrapping_add(0x50), s.wrapping_add(0x10));
        vu0_copy_matrix(c, s.wrapping_add(0x10), out);
        frame.restore(c, S0, 0x150);
        node_matrix_epilogue(c, frame)
    })
}

pub(crate) fn node_matrix_epilogue(c: &mut Cpu, frame: Frame) -> Flow {
    c.cycles += 6;
    frame.restore(c, S1, 0x140);
    frame.restore(c, S2, 0x130);
    frame.restore(c, S3, 0x120);
    frame.restore_ra(c, 0x110);
    frame.close(c);
    Ok(())
}

// ---------------------------------------------------------------------------
// WorldObj_dtor (0x34fbf0, instancenode.cpp)

/// `void WorldObj::Kill()` (0x34fd90): in the instance node (+0x18) flags
/// word (+8) the low half is replaced by the high half and bit 2 (dead) is
/// set; then `this->SetState(3)` through vtable (+0xc) slot +8.
pub fn world_obj_kill(c: &mut Cpu) {
    const NODE: u32 = 0x18;
    const FLAGS: u32 = 0x8;
    const VTABLE: u32 = 0xc;
    guest(c, |c| {
        c.cycles += 18;
        let frame = Frame::open(c, 0x10);
        let me = c.g[A0][0];
        c.g[A2][0] = me;
        frame.save_ra(c, 0);
        let mask = 0xffff_ffff_ffff_0000u64;
        let node = c.lw((me as u32).wrapping_add(NODE));
        let flags = c.lw((node as u32).wrapping_add(FLAGS)) & mask;
        c.sw((node as u32).wrapping_add(FLAGS), flags);
        let node = c.lw((me as u32).wrapping_add(NODE));
        c.g[A0][0] = node;
        let flags = c.lw((node as u32).wrapping_add(FLAGS));
        let high = sx(((flags as u32) as i32 >> 16) as u32);
        c.sw((node as u32).wrapping_add(FLAGS), flags | high);
        let node = c.lw((me as u32).wrapping_add(NODE));
        c.g[V1][0] = node;
        let flags = c.lw((node as u32).wrapping_add(FLAGS)) | 0x2;
        c.g[V0][0] = flags;
        c.sw((node as u32).wrapping_add(FLAGS), flags);
        if me != 0 {
            c.cycles += 6;
            let vt = c.lw((me as u32).wrapping_add(VTABLE));
            c.g[V0][0] = vt;
            c.g[A1][0] = 0x3;
            let delta = c.lh((vt as u32).wrapping_add(0x8));
            let method = c.lw((vt as u32).wrapping_add(0xc));
            c.g[V1][0] = method;
            c.g[A0][0] = sx((me as u32).wrapping_add(delta as u32));
            call_ptr(c, method as u32, 0x0034_fdf0)?;
        }
        c.cycles += 3;
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// WorldObj_GetBoundBox (0x350570).

/// `cInstanceNode` fields: the node's matrix data (+0x18) with the centre
/// (world translation) at +0x40, the first box corner at +0x60..+0x68 and
/// the second at +0x6c..+0x74.
pub(crate) const WORLDOBJ_NODE: u32 = 0x18;

pub(crate) const WORLDOBJ_CENTRE: u32 = 0x40;

pub(crate) const WORLDOBJ_CORNER_0: u32 = 0x60;

pub(crate) const WORLDOBJ_CORNER_1: u32 = 0x6c;

/// `void cInstanceNode_getBoundBoxInfo(cInstanceNode* self, sIbVec4 box[2],
/// float* radius)` (0x350570): fill the two box corners (w = 1) and return
/// the largest distance from the node's centre to a corner of the box they
/// span. Frame 0x40 (the probe vector at +0x10, the centre at +0).
pub fn world_obj_get_bound_box(c: &mut Cpu) {
    c.cycles += 32;
    c.g[V0][0] = Addr(r32(c, A0).wrapping_add(WORLDOBJ_NODE)).lw(c);
    let frame = Frame::open(c, 0x40);
    c.g[AT][0] = 0x3f80_0000;
    c.mtc1(1, 2); // f2 = 1.0 (w)
    c.g[T0][0] = sx(r32(c, A1).wrapping_add(0x10)); // mx = box[1]
    c.lwc1(0, r32(c, V0).wrapping_add(WORLDOBJ_CORNER_0));
    c.g[T1][0] = c.g[SP][0]; // &centre
    c.mtc1(0, 3); // f3 = best = 0.0 (through the zero register)
    c.mov_s(4, 2); // f4 = 1.0
    c.swc1(0, frame.at(c, 0));
    c.g[A3][0] = 0;
    c.lwc1(0, r32(c, V0).wrapping_add(WORLDOBJ_CORNER_0 + 4));
    c.swc1(0, frame.at(c, 4));
    c.lwc1(1, r32(c, V0).wrapping_add(WORLDOBJ_CORNER_0 + 8));
    c.swc1(2, frame.at(c, 0xc));
    c.swc1(1, frame.at(c, 8));
    c.lq(2, frame.at(c, 0));
    c.sq(2, r32(c, A1));
    c.g[V1][0] = Addr(r32(c, A0).wrapping_add(WORLDOBJ_NODE)).lw(c);
    c.lwc1(0, r32(c, V1).wrapping_add(WORLDOBJ_CORNER_1));
    c.swc1(0, frame.at(c, 0));
    c.lwc1(1, r32(c, V1).wrapping_add(WORLDOBJ_CORNER_1 + 4));
    c.swc1(1, frame.at(c, 4));
    c.lwc1(0, r32(c, V1).wrapping_add(WORLDOBJ_CORNER_1 + 8));
    c.swc1(0, frame.at(c, 8));
    c.lq(2, frame.at(c, 0));
    c.sq(2, r32(c, A1).wrapping_add(0x10));
    c.g[V1][0] = Addr(r32(c, A0).wrapping_add(WORLDOBJ_NODE)).lw(c);
    c.lq(2, r32(c, V1).wrapping_add(WORLDOBJ_CENTRE));
    c.sq(2, frame.at(c, 0));
    c.g[V0][0] = c.g[A3][0] & 1;
    loop {
        // x/y/z of corner (A3 & 1/2/4 ? box[0] : box[1]).
        c.cycles += 2;
        if c.g[V0][0] == 0 {
            c.lwc1(2, r32(c, T0));
        } else {
            c.cycles += 1;
            c.lwc1(2, r32(c, A1));
        }
        c.cycles += 3;
        c.g[V0][0] = c.g[A3][0] & 2;
        if c.g[V0][0] == 0 {
            c.lwc1(1, r32(c, T0).wrapping_add(4));
        } else {
            c.cycles += 1;
            c.lwc1(1, r32(c, A1).wrapping_add(4));
        }
        c.cycles += 3;
        c.g[V0][0] = c.g[A3][0] & 4;
        if c.g[V0][0] == 0 {
            c.lwc1(0, r32(c, T0).wrapping_add(8));
        } else {
            c.cycles += 1;
            c.lwc1(0, r32(c, A1).wrapping_add(8));
        }
        c.cycles += 23;
        c.swc1(2, frame.at(c, 0x10));
        c.swc1(1, frame.at(c, 0x14));
        c.swc1(0, frame.at(c, 0x18));
        c.swc1(4, frame.at(c, 0x1c));
        c.lqc2(3, frame.at(c, 0x10));
        c.lqc2(4, c.g[T1][0] as u32);
        c.vu0().sub(0b1111, 5, 3, Src::Vec(4)); // c - centre
        c.sqc2(5, frame.at(c, 0x30));
        c.lq(2, frame.at(c, 0x30));
        c.sq(2, frame.at(c, 0x20));
        c.lqc2(3, frame.at(c, 0x20));
        c.lqc2(5, frame.at(c, 0x20));
        c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
        c.vu0().mul(0b1111, 4, 3, Src::Vec(5));
        c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
        c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
        c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W)); // dot(c - centre)
        c.qmfc2(3, 4);
        c.mtc1(3, 0);
        c.c_lt_s(3, 0);
        if c.fcc() {
            c.mov_s(3, 0); // best = l
        }
        c.cycles += 4;
        c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(1));
        c.g[V0][0] = ((c.g[A3][0] as i64) < 8) as u64;
        if c.g[V0][0] == 0 {
            c.cycles += 4;
            c.sqrt_s(0, 3);
            c.swc1(0, r32(c, A2));
            frame.close(c);
            return;
        }
        c.g[V0][0] = c.g[A3][0] & 1;
        if event_due(c) {
            deliver_event_here(c, 0x0035_05f0);
        }
    }
}

// ---------------------------------------------------------------------------
// WorldObj_RunKillScript (0x34fcc0).

// ---------------------------------------------------------------------------
// WorldObj_KillRestorable (0x34fd00).

/// `this + off` read as a word (`lw`), for `cUIVector` code.
#[inline]
pub(crate) fn ui_vector_lw(c: &mut Cpu, this: u64, off: u32) -> u64 {
    Addr((this as u32).wrapping_add(off)).lw(c)
}

// ---------------------------------------------------------------------------
// WorldObj_BuildMatrices (0x350288)

/// One bone of `cInstanceNode::makeAnimMats`: the bone's local matrix (at
/// `a0`) with its translation row scaled by `scale` (on the stack at `sp`),
/// times `parent` (VU0, into `sp + 0xb0`), copied through `sp + 0x10` to
/// `out`. `swap_xy`: the root case loads the x/y scale into f6/f7 instead of
/// f7/f6.
pub(crate) fn world_obj_build_bone(c: &mut Cpu, parent: u32, out: u32, swap_xy: bool) {
    use ssx3_ee_rt::vu0::{Src, W, X, Y, Z};
    let sp = sp(c);
    let bone = Addr((c.g[A3][0] as u32).wrapping_add(0xc)).lw(c);
    c.g[A0][0] = bone;
    let bone = bone as u32;
    let (fx, fy) = if swap_xy { (6, 7) } else { (7, 6) };
    c.lwc1(fx, sp);
    c.lq(V0, bone);
    c.lwc1(fy, sp + 4);
    c.sq(V0, sp + 0x90);
    c.sq(V0, sp + 0x50);
    c.lwc1(5, sp + 8);
    c.lq(V0, bone + 0x10);
    c.lwc1(4, sp + 0xc);
    c.sq(V0, sp + 0x90);
    c.sq(V0, sp + 0x60);
    c.lq(V1, bone + 0x20);
    c.sq(V1, sp + 0x90);
    c.sq(V1, sp + 0x70);
    c.lq(V0, bone + 0x30);
    c.sq(V0, sp + 0xa0);
    // Translation row * (s, s, s, 1).
    c.lwc1(1, sp + 0xa0);
    c.lwc1(2, sp + 0xa4);
    c.lwc1(3, sp + 0xa8);
    c.mul_s(1, 1, fx);
    c.lwc1(0, sp + 0xac);
    c.mul_s(2, 2, fy);
    c.mul_s(3, 3, 5);
    c.mul_s(0, 0, 4);
    c.swc1(1, sp + 0x90);
    c.swc1(2, sp + 0x94);
    c.swc1(3, sp + 0x98);
    c.swc1(0, sp + 0x9c);
    c.lq(V0, sp + 0x90);
    c.sq(V0, sp + 0x80);
    // (sp+0xb0) = local (sp+0x50) * parent.
    let local = c.g[T5][0] as u32;
    for i in 0..4u32 {
        c.lqc2(4 + i as usize, parent.wrapping_add(0x10 * i));
    }
    for i in 0..4u32 {
        c.lqc2(8 + i as usize, local.wrapping_add(0x10 * i));
    }
    for i in 0..4u8 {
        c.vu0().mula(0b1111, 4, Src::Bc(8 + i, X));
        c.vu0().madda(0b1111, 5, Src::Bc(8 + i, Y));
        c.vu0().madda(0b1111, 6, Src::Bc(8 + i, Z));
        c.vu0().madd(0b1111, 12 + i, 7, Src::Bc(8 + i, W));
    }
    let product = c.g[T0][0] as u32;
    let copy = c.g[T1][0] as u32;
    for i in 0..4u32 {
        c.sqc2(12 + i as usize, product + 0x10 * i);
    }
    crate::game::object::instancenode::vu0_copy_matrix(c, product, copy);
    crate::game::object::instancenode::vu0_copy_matrix(c, copy, out);
}

/// `void cInstanceNode::makeAnimMats(cInstanceNode* this, const t4Matrix*
/// root, t4Matrix* out)` (0x350288): for each skeleton bone (16-byte
/// entries: parent index, ..., local matrix pointer at +0xc), its animation
/// matrix = local matrix (translation scaled by the instance scale) times
/// its parent's (or `root` for parentless bones).
pub fn world_obj_build_matrices_2(c: &mut Cpu) {
    c.cycles += 15;
    let inst = Addr((c.g[A0][0] as u32).wrapping_add(0x18)).lw(c);
    c.g[V0][0] = inst;
    c.g[SP][0] = sx(sp(c).wrapping_sub(0xf0));
    c.g[AT][0] = 0x3f80_0000;
    c.f[1] = 0x3f80_0000;
    c.g[T7][0] = c.g[A1][0];
    let skel = ui_vector_lw(c, inst, 0x80);
    c.g[T6][0] = skel;
    c.lwc1(0, (inst as u32).wrapping_add(0x84));
    c.g[A3][0] = ui_vector_lw(c, skel, 8);
    let sp = sp(c);
    c.swc1(0, sp + 8);
    c.swc1(1, sp + 0xc);
    c.swc1(0, sp);
    c.swc1(0, sp + 4);
    c.g[V0][0] = ui_vector_lw(c, skel, 4);
    c.g[T4][0] = 0;
    if (c.g[V0][0] as i64) > 0 {
        c.cycles += 7;
        c.g[T2][0] = c.g[A2][0];
        c.g[T8][0] = u64::MAX;
        c.g[T1][0] = sx(sp + 0x10);
        c.g[T0][0] = sx(sp + 0xb0);
        c.g[T5][0] = sx(sp + 0x50);
        c.g[T3][0] = c.g[T2][0];
        loop {
            c.cycles += 3;
            let parent = Addr(c.g[A3][0] as u32).lw(c);
            c.g[A1][0] = sx((parent as u32) << 6);
            if parent != c.g[T8][0] {
                c.cycles += 77;
                let pm = (c.g[A1][0] as u32).wrapping_add(c.g[A2][0] as u32);
                c.g[A1][0] = sx(pm);
                let out = c.g[T2][0] as u32;
                world_obj_build_bone(c, pm, out, false);
            } else {
                c.cycles += 75;
                let root = c.g[T7][0] as u32;
                let out = c.g[T3][0] as u32;
                world_obj_build_bone(c, root, out, true);
            }
            let skel = c.g[T6][0];
            c.g[V0][0] = ui_vector_lw(c, skel, 4);
            c.cycles += 6;
            c.g[T4][0] = sx((c.g[T4][0] as u32).wrapping_add(1));
            c.g[T3][0] = sx((c.g[T3][0] as u32).wrapping_add(0x40));
            c.g[T2][0] = sx((c.g[T2][0] as u32).wrapping_add(0x40));
            let more = (c.g[T4][0] as i64) < (c.g[V0][0] as i64);
            c.g[V0][0] = more as u64;
            c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x10));
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0035_02e0);
            }
        }
    }
    c.cycles += 2;
    c.g[SP][0] = sx(sp.wrapping_add(0xf0));
    abi::ret(c);
}

/// `void ModObj_RunScriptEvent19b8(?, obj, a, b)` (0x34fe00): shift the
/// arguments down and call `WScriptMan_ObjTriggerHook(obj, a, b)`.
pub fn oc436_mod_obj_run_script_event_19b8(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 9;
        c.g[A0][0] = c.g[A1][0];
        let frame = Frame::open(c, 0x10);
        c.g[A1][0] = c.g[A2][0];
        frame.save_ra(c, 0);
        c.g[A2][0] = c.g[A3][0];
        call_ptr(c, 0x002d_19b8, 0x0034_fe18)?;
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

/// `void WorldObj_RunInstanceScript1a78(WorldObj *self)` (0x34fca0): run the
/// script hook at `self+0x18` through `WScriptMan_RunObjScript0Hook`
/// (0x2d1a78) and return.
pub fn world_obj_run_instance_script_1a78(c: &mut Cpu) {
    tail_wrapper(c, Some(0x18), Target::Table(0x002d_1a78), 0x0034_fcb0);
}

/// `void WorldObj_RunUpdateScript(WorldObj *self)` (0x34fce0): as the
/// instance-script version, through the script hook at 0x2d1a30.
pub fn world_obj_run_update_script(c: &mut Cpu) {
    tail_wrapper(c, Some(0x18), Target::Table(0x002d_1a30), 0x0034_fcf0);
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::fakes;
    use crate::difftest::fakes::covered;
    use crate::difftest::fakes::machine;
    use crate::difftest::fakes::vtable;
    use crate::difftest::fakes::FAKE;

    use crate::difftest::DATA;

    pub(crate) use crate::game::fe::ovtemplatepausemenu::tests::setup;

    pub(crate) use crate::game::sound::bankmonitor::tests::SEEDS_4 as SEEDS;
    use ssx3_ee as ee;

    #[test]
    fn instance_has_anim_nodes_matches() {
        check(
            ee::s11::f_00350698__generated,
            instance_has_anim_nodes,
            SEEDS,
            &|c, seed| {
                let _ = machine(c, seed, 0x350698, 0);
                let self_at = DATA + 0x200;
                let list = DATA + 0x300;
                let entries = DATA + 0x400;
                c.g[A0][0] = self_at as u64;
                c.bus.write32(self_at + 0x80, list);
                c.bus.write32(list + 4, (seed % 4) as u32);
                c.bus.write32(list + 8, entries);
                for k in 0..3u32 {
                    let hit = seed % 2 == 0 && k == seed % 3;
                    c.bus.write32(entries + 0x10 * k + 8, hit as u32);
                }
            },
        );
    }

    #[test]
    fn world_obj_replace_with_dead_node_matches() {
        check(
            ssx3_ee::s11::f_0034fe28__generated,
            world_obj_replace_with_dead_node,
            80,
            &|c, seed| {
                let mut r = setup(c, seed, 0x34fe28);
                c.g[A0][0] = (DATA + 0x800) as u64;
                c.bus.write32(DATA + 0x800 + 0x18, r.next_u32());
                if seed % 2 == 0 {
                    c.bus.write32(DATA + 0x800 + 0xc, 0);
                } else {
                    let vt = vtable(c, &mut r, &[8]);
                    c.bus.write32(DATA + 0x800 + 0xc, vt);
                }
            },
        );
    }

    /// Instance_GetNodeMatrix: no owner, or an owner (fake v-table) that
    /// has the node's matrix or not; node -1, the root node or a node with
    /// one or two parents; random matrices and scale.
    #[test]
    fn instance_get_node_matrix_matches() {
        covered(
            ee::s11::f_0034fed8__generated,
            instance_get_node_matrix,
            300,
            &|c, seed| {
                let mut r = machine(c, seed, 0x34fed8, 2);
                c.pc = 0x0034_fed8;
                let inst = DATA;
                let skel = DATA + 0x400;
                let nodes = DATA + 0x500;
                let mats = DATA + 0x1000;
                let out = DATA + 0x3000;
                let owner = DATA + 0x600;
                for k in 0..0x10 {
                    c.bus.write32(inst + 0x10 + 4 * k, r.f32(4.0));
                }
                c.bus.write32(inst + 0x84, r.f32(2.0));
                c.bus.write32(inst + 0x80, skel);
                c.bus.write32(skel + 8, nodes);
                // Nodes 0..3: 0 is the root, 1 -> 0, 2 -> 1, 3 -> 0.
                for (n, parent) in [(0u32, u32::MAX), (1, 0), (2, 1), (3, 0)] {
                    c.bus.write32(nodes + 0x10 * n, parent);
                    c.bus.write32(nodes + 0x10 * n + 0xc, mats + 0x40 * n);
                }
                for k in 0..0x40 {
                    c.bus.write32(mats + 4 * k, r.f32(4.0));
                }
                let with_owner = seed % 3 == 0;
                if with_owner {
                    let vt = fakes::vtable(c, &mut r, &[0xc0, 0xd0, 0xe8]);
                    c.bus.write32(inst + 0xc, owner);
                    c.bus.write32(owner + 0xc, vt);
                    // HasNodeMatrix: a fake answering non-zero, or the real
                    // `Rider_ReturnZero_25b8` (0x1125b8). The matrix calls answer
                    // matrix pointers.
                    if r.next_u32() % 2 == 0 {
                        c.bus.write32(vt + 0xd4, 0x0011_25b8);
                        c.bus.write32(fakes::LOG_RESULTS, mats + 0x40);
                    } else {
                        c.bus.write32(fakes::LOG_RESULTS, mats + 0x80);
                        c.bus.write32(fakes::LOG_RESULTS + 4, mats + 0x40);
                    }
                }
                let node = match r.next_u32() % 5 {
                    0 => u32::MAX,
                    k => k - 1,
                };
                c.g[A0][0] = sx(inst);
                c.g[A1][0] = sx(node);
                c.g[A2][0] = sx(out);
            },
        );
    }

    /// `WorldObj_Kill`: an object with a node whose flags word is random
    /// (high half sign bit set or not) and a vtable whose slot +8 is a fake;
    /// on 1 in 8 seeds the object pointer is null (the flag writes go
    /// through low RAM and no call is made).
    #[test]
    fn world_obj_kill_matches() {
        const ME: u32 = DATA;
        const NODE: u32 = DATA + 0x100;
        const VT: u32 = DATA + 0x200;
        covered(
            ee::s11::f_0034fd90__generated,
            world_obj_kill,
            300,
            &|c, seed| {
                let mut r = machine(c, seed, 0x34fd90, 1);
                c.pc = 0x0034_fd90;
                c.bus.write32(ME + 0x18, NODE);
                c.bus.write32(NODE + 8, r.next_u32());
                c.bus.write32(ME + 0xc, VT);
                c.bus.write16(VT + 8, (r.next_u32() % 0x20) as u16 & !3);
                c.bus.write32(VT + 0xc, FAKE);
                c.bus
                    .write32(0x18, if seed % 2 == 0 { 0 } else { NODE + 0x40 });
                c.g[A0][0] = if seed % 8 == 0 { 0 } else { sx(ME) };
            },
        );
    }

    // -- 0x00350570 WorldObj_GetBoundBox --------------------------------------

    /// `WorldObj_GetBoundBox`: random corners and centre (edge-case floats,
    /// zeroes, wide ranges) on the node's matrix data; the eight probe
    /// corners are the combinations of the two box corners.
    #[test]
    fn world_obj_get_bound_box_matches() {
        use crate::difftest::{check, scramble, Rng, DATA};
        const SELF: u32 = DATA;
        const NODE: u32 = DATA + 0x100;
        const BOX: u32 = DATA + 0x400;
        const RADIUS: u32 = DATA + 0x500;
        check(
            ee::s11::f_00350570__generated,
            world_obj_get_bound_box,
            240,
            &|c, seed| {
                let mut r = Rng(0x3505_7000 ^ (seed as u64) << 8);
                scramble(c, &mut r);
                c.g[A0][0] = sx(SELF);
                c.g[A1][0] = sx(BOX);
                c.g[A2][0] = sx(RADIUS);
                c.bus.write32(SELF + WORLDOBJ_NODE, NODE);
                for k in 0..0x80u32 {
                    let v = match (seed as u32 + k) % 7 {
                        0 => r.edge_f32(),
                        1 => 0,
                        _ => r.f32(1e5),
                    };
                    c.bus.write32(NODE + 4 * k, v);
                }
            },
        );
    }

    use crate::difftest::fill;

    use crate::difftest::GAME_GP;

    use crate::difftest::scramble;
    use crate::difftest::Rng;

    /// Fill `words` floats at `addr` within +-`range`.
    pub(crate) fn oc383_floats(c: &mut Cpu, r: &mut Rng, addr: u32, words: u32, range: f32) {
        for i in 0..words {
            let v = r.f32(range);
            c.bus.write32(addr + 4 * i, v);
        }
    }

    #[test]
    fn world_obj_build_matrices_matches() {
        check(
            ee::s11::f_00350288__generated,
            world_obj_build_matrices_2,
            300,
            &|c, seed| {
                let mut r = Rng(0x0288 ^ (seed as u64) << 16);
                scramble(c, &mut r);
                c.pc = 0x0035_0288;
                let this = DATA;
                let inst = DATA + 0x100;
                let skel = DATA + 0x200;
                let bones = DATA + 0x300;
                let root = DATA + 0x800;
                let out = DATA + 0x1000;
                c.bus.write32(this + 0x18, inst);
                c.bus.write32(inst + 0x80, skel);
                c.bus.write32(inst + 0x84, r.f32(3.0));
                let n = seed % 6;
                c.bus
                    .write32(skel + 4, if seed % 11 == 10 { 0xffff_fffe } else { n });
                c.bus.write32(skel + 8, bones);
                for i in 0..n {
                    let b = bones + 0x10 * i;
                    // Parent: -1 (root) or an earlier bone.
                    let parent = if i == 0 || r.next_u32() % 3 == 0 {
                        u32::MAX
                    } else {
                        r.next_u32() % i
                    };
                    c.bus.write32(b, parent);
                    let local = DATA + 0x2000 + 0x40 * i;
                    c.bus.write32(b + 0xc, local);
                    oc383_floats(c, &mut r, local, 16, 2.0);
                }
                oc383_floats(c, &mut r, root, 16, 2.0);
                fill(c, &mut r, out, 0x60);
                c.g[A0][0] = sx(this);
                c.g[A1][0] = sx(root);
                c.g[A2][0] = sx(out);
            },
        );
    }

    pub(crate) use crate::game::object::instanceman::tests::gate_on;
    pub(crate) use crate::game::object::instanceman::tests::SEEDS as SEEDS_2;

    pub(crate) use crate::game::object::instanceman::tests::install_fakes;

    #[test]
    fn world_obj_run_instance_script_1a78_matches() {
        check(
            ee::s11::f_0034fca0__generated,
            world_obj_run_instance_script_1a78,
            SEEDS_2,
            &|c, seed| {
                let mut r = Rng(0x587_1a78 ^ seed as u64);
                scramble(c, &mut r);
                gate_on(c);
                c.g[GP][0] = sx(GAME_GP);
                c.pc = 0x0034_fca0;
                let obj = DATA + 0x100 + (seed % 4) * 0x40;
                c.g[A0][0] = sx(obj);
                c.bus.write32(obj + 0x18, DATA + 0x200);
            },
        );
    }

    #[test]
    fn world_obj_run_update_script_matches() {
        install_fakes();
        check(
            ee::s11::f_0034fce0__generated,
            world_obj_run_update_script,
            SEEDS_2,
            &|c, seed| {
                let mut r = Rng(0x587_fce0 ^ seed as u64);
                scramble(c, &mut r);
                gate_on(c);
                c.pc = 0x0034_fce0;
                let obj = DATA + 0x100 + (seed % 4) * 0x40;
                c.g[A0][0] = sx(obj);
                c.bus.write32(obj + 0x18, DATA + 0x200);
            },
        );
    }

    /// `ModObj_RunScriptEvent19b8` against the generated body: the object and the two event
    /// words (random registers) move down one argument for `WScriptMan_ObjTriggerHook`. A third
    /// of the seeds unwind at the call.
    #[test]
    fn mod_obj_run_script_event_19b8_matches() {
        crate::difftest::fakes::check_reaching(
            ssx3_ee::s11::f_0034fe00__generated,
            oc436_mod_obj_run_script_event_19b8,
            200,
            &[0x0034_fe18],
            &|c, seed| {
                crate::game::ai::rider::tests::oc436_machine(c, seed, 0x0034_fe00, 1);
            },
        );
    }
}
