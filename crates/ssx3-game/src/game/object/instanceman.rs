//! `src/object/instanceman.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::addu;
use crate::abi::r32;
use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;
use crate::call::tail_wrapper;
use crate::call::Callee;
use crate::call::Frame;
use crate::call::Target;
use crate::events::deliver_event_here;
use crate::events::event_due;

pub(crate) use crate::game::main::ssxapp::oc429_at;
use crate::guest::Addr;
use crate::ps2f::FpuF32;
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
    (0x0035_1b40, mesh_anim_ctor_2, "MeshAnim_ctor_2"),
    (0x0035_13d0, intersect_info_clear, "IntersectInfo_Clear"),
    (
        0x0035_2230,
        mesh_anim_randomize_nodes,
        "MeshAnim_RandomizeNodes",
    ),
    (0x0035_2208, mesh_anim_v01, "MeshAnim_v01"),
    (
        0x0035_1270,
        instances_man_copy_instance,
        "InstancesMan_CopyInstance",
    ),
    (0x0035_1330, intersect_info_ctor, "IntersectInfo_ctor"),
    (
        0x0035_1410,
        intersect_info_save_channels,
        "IntersectInfo_SaveChannels",
    ),
    (
        0x0035_1448,
        intersect_info_load_channels,
        "IntersectInfo_LoadChannels",
    ),
    (0x0035_1480, intersect_info_ctor_2, "IntersectInfo_ctor_2"),
    (0x0035_1a10, intersect_info_ctor_3, "IntersectInfo_ctor_3"),
    (
        0x0035_1a60,
        intersect_info_evaluate_channels,
        "IntersectInfo_EvaluateChannels",
    ),
    (0x0035_2168, mesh_anim_ctor, "MeshAnim_ctor"),
    (0x0035_2780, mesh_anim_kill_2, "MeshAnim_Kill"),
];

/// Direct and cross-shard callees, by guest address.
pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Intersect info.

// ---------------------------------------------------------------------------
// Instance manager.

// ---------------------------------------------------------------------------
// IntersectInfo_Evaluate (0x351538)

// ---------------------------------------------------------------------------
// MeshAnim_Render (0x352810)

/// MeshAnim: the model.
pub(crate) const MESH_ANIM_MODEL: u32 = 0x18;

// ---------------------------------------------------------------------------
// MeshAnim_Update (0x352500)

// ---------------------------------------------------------------------------
// IntersectInfo_FindKeySegment (0x351a80)

// ---------------------------------------------------------------------------
// MeshAnim_ctor_2 (0x351b40)
// ---------------------------------------------------------------------------

/// The MeshAnim vtable (`D_0048F6D8`).
pub(crate) const MESH_ANIM_VTABLE: u32 = 0x0048_f6d8;

/// MeshAnim fields: vtable, model (world node), copied def values, the
/// per-tick spin, the bind-pose quaternions (+0x30) and positions (+0x3b0)
/// of each bone, the two def vectors (+0x390, +0x3a0).
pub(crate) const MESH_ANIM_VT: u32 = 0xc;

pub(crate) const MESH_ANIM_F1C: u32 = 0x1c;

pub(crate) const MESH_ANIM_SPIN: u32 = 0x20;

pub(crate) const MESH_ANIM_F24: u32 = 0x24;

pub(crate) const MESH_ANIM_QUATS: u32 = 0x30;

pub(crate) const MESH_ANIM_VEC_A: u32 = 0x390;

pub(crate) const MESH_ANIM_VEC_B: u32 = 0x3a0;

pub(crate) const MESH_ANIM_POSITIONS: u32 = 0x3b0;

pub(crate) const MESH_ANIM_F6B0: u32 = 0x6b0;

pub(crate) const MESH_ANIM_F6B4: u32 = 0x6b4;

/// Mesh-animation definition fields.
pub(crate) const MESH_ANIM_DEF_F4: u32 = 0x4;

pub(crate) const MESH_ANIM_DEF_F8: u32 = 0x8;

pub(crate) const MESH_ANIM_DEF_SRC_SCALE: u32 = 0xc;

pub(crate) const MESH_ANIM_DEF_F10: u32 = 0x10;

pub(crate) const MESH_ANIM_DEF_VEC_A: u32 = 0x14;

pub(crate) const MESH_ANIM_DEF_VEC_B: u32 = 0x20;

pub(crate) const MESH_ANIM_DEF_ANGLE: u32 = 0x2c;

pub(crate) const MESH_ANIM_DEF_F30: u32 = 0x30;

pub(crate) const MESH_ANIM_DEF_MODEL: u32 = 0x34;

pub(crate) const MESH_ANIM_DEF_BONE: u32 = 0x38;

/// Model (world node) fields: flags, root matrix, skeleton, uniform scale.
pub(crate) const MESH_ANIM_NODE_FLAGS: u32 = 0x8;

pub(crate) const MESH_ANIM_NODE_ROOT: u32 = 0x10;

pub(crate) const MESH_ANIM_NODE_SKEL: u32 = 0x80;

pub(crate) const MESH_ANIM_NODE_SCALE: u32 = 0x84;

/// Skeleton: bone count and bone array (0x10 per bone: parent index at
/// +0, bind matrix pointer at +0xc).
pub(crate) const MESH_ANIM_SKEL_COUNT: u32 = 0x4;

pub(crate) const MESH_ANIM_SKEL_BONES: u32 = 0x8;

pub(crate) const MESH_ANIM_BONE_MTX: u32 = 0xc;

/// Owner object virtual slots: root matrix, "has bone matrices", bone
/// matrices, and the notification (vtable +8, called with 3).
pub(crate) const MESH_ANIM_OWNER_ROOT: u32 = 0xc0;

pub(crate) const MESH_ANIM_OWNER_HAS_MATS: u32 = 0xd0;

pub(crate) const MESH_ANIM_OWNER_MATS: u32 = 0xd8;

pub(crate) const MESH_ANIM_OWNER_NOTIFY: u32 = 0x8;

/// Frame layout: 24 local bone matrices at 0, scratch at 0x600.. (the
/// scale vector / Mat4_ToPosQuat output at 0x600, the copied matrix at
/// 0x610, the scaled bind matrix at 0x650, temporaries at 0x690/0x6a0, the
/// product at 0x6b0).
pub(crate) const MESH_ANIM_FRAME: u32 = 0x790;

pub(crate) const MESH_ANIM_SCRATCH: u32 = 0x600;

/// The array-constructor countdown (`v1` from 0x17 down to -1, a0 = -1),
/// with the delay-slot instruction `delay`, back-edge event checks at
/// `head`.
pub(crate) fn mesh_anim_ctor_2_countdown(c: &mut Cpu, head: u32, delay: fn(&mut Cpu)) {
    loop {
        c.cycles += 7;
        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(1));
        let more = c.g[V1][0] != c.g[A0][0];
        delay(c);
        if !more {
            return;
        }
        if event_due(c) {
            deliver_event_here(c, head);
        }
    }
}

/// `def->model.get()`: resolve the model handle (low byte: table entry,
/// rest: slot) through the world instance; v0 = the instance or 0. Runs
/// after `World_GetInstance` returned the world in v0.
pub(crate) fn mesh_anim_ctor_2_resolve_handle(c: &mut Cpu) {
    let def = r32(c, S4);
    c.g[V1][0] = Addr(r32(c, V0)).lw(c);
    c.g[A1][0] = Addr(def + MESH_ANIM_DEF_MODEL).lw(c);
    c.g[A0][0] = Addr(r32(c, V1).wrapping_add(8)).lw(c);
    c.g[V0][0] = sx(((c.g[A1][0] & 0xff) as u32) << 2);
    c.g[V0][0] = addu(c.g[V0][0], c.g[A0][0]);
    c.g[V1][0] = Addr(r32(c, V0)).lw(c);
    c.g[V0][0] = sx(r32(c, A1) >> 8);
    if c.g[V1][0] != 0 {
        c.cycles += 7;
        c.g[A0][0] = Addr(r32(c, V1).wrapping_add(0x1c)).lw(c);
        c.g[V0][0] = sx(r32(c, V0) << 2);
        c.g[V0][0] = addu(c.g[V0][0], c.g[A0][0]);
        c.g[V1][0] = Addr(r32(c, V0)).lw(c);
        c.g[V0][0] = sx(r32(c, V1) >> 8);
        let live = c.g[V0][0] != 0;
        c.g[V0][0] = sx(r32(c, V0) << 2);
        if live {
            return;
        }
    }
    c.cycles += 1;
    c.g[V0][0] = 0;
}

/// Pick the object the bones hang off: `owner` (s0), replaced by the
/// owner of the def's model instance when the def names one. Also sets
/// the default root matrix (s2 = model + 0x10).
pub(crate) fn mesh_anim_ctor_2_pick_owner(c: &mut Cpu) -> crate::call::Flow {
    c.cycles += 6;
    let this = r32(c, S3);
    let def = r32(c, S4);
    c.g[V1][0] = Addr(this + MESH_ANIM_MODEL).lw(c);
    c.g[V0][0] = Addr(def + MESH_ANIM_DEF_MODEL).lw(c);
    c.g[S0][0] = c.g[S6][0];
    c.g[V0][0] = !c.g[V0][0];
    c.g[S2][0] = addu(c.g[V1][0], MESH_ANIM_NODE_ROOT as u64);
    if c.g[V0][0] == 0 {
        return Ok(());
    }
    c.cycles += 11;
    call_ptr(c, 0x002d_1bd8, 0x0035_1c5c)?; // World_GetInstance
    mesh_anim_ctor_2_resolve_handle(c);
    c.cycles += 2;
    if c.g[V0][0] != 0 {
        c.cycles += 2;
        c.g[V0][0] = Addr(r32(c, V0).wrapping_add(0xc)).lw(c);
        if c.g[V0][0] != 0 {
            c.g[S0][0] = c.g[V0][0];
        }
    }
    Ok(())
}

/// Virtual call on the bone owner (s0): `vt = *(s0 + 0xc)`, `this + delta`.
pub(crate) fn mesh_anim_ctor_2_owner_call(
    c: &mut Cpu,
    slot: u32,
    ret_to: u32,
) -> crate::call::Flow {
    let obj = c.g[S0][0];
    c.g[V1][0] = Addr((obj as u32).wrapping_add(0xc)).lw(c);
    let vt = r32(c, V1);
    c.g[A0][0] = Addr(vt.wrapping_add(slot)).lh(c);
    c.g[V0][0] = Addr(vt.wrapping_add(slot + 4)).lw(c);
    c.g[A0][0] = addu(obj, c.g[A0][0]);
    let method = r32(c, V0);
    call_ptr(c, method, ret_to)
}

/// Ask the owner for the root matrix (s2) and, when it has them, its bone
/// matrices (s1); a def bone index instead roots the skeleton at that
/// owner bone and builds local matrices (s1 = sp).
pub(crate) fn mesh_anim_ctor_2_owner_matrices(c: &mut Cpu) -> crate::call::Flow {
    c.cycles += 2;
    if c.g[S0][0] == 0 {
        return Ok(());
    }
    c.cycles += 13;
    mesh_anim_ctor_2_owner_call(c, MESH_ANIM_OWNER_ROOT, 0x0035_1ccc)?;
    c.g[S2][0] = c.g[V0][0];
    mesh_anim_ctor_2_owner_call(c, MESH_ANIM_OWNER_HAS_MATS, 0x0035_1ce4)?;
    if c.g[V0][0] == 0 {
        return Ok(());
    }
    c.cycles += 10;
    mesh_anim_ctor_2_owner_call(c, MESH_ANIM_OWNER_MATS, 0x0035_1d00)?;
    c.g[S1][0] = c.g[V0][0];
    let def = r32(c, S4);
    c.g[V1][0] = Addr(def + MESH_ANIM_DEF_BONE).lw(c);
    c.g[V0][0] = u64::MAX;
    let no_bone = c.g[V1][0] == c.g[V0][0];
    c.g[V0][0] = sx(r32(c, V1) << 6);
    if !no_bone {
        c.cycles += 2;
        c.g[S2][0] = addu(c.g[S1][0], c.g[V0][0]);
        c.g[S1][0] = c.g[SP][0];
    }
    Ok(())
}

/// VU0 4x4 product `out = a * b` (rows of `b` combine the rows of `a`):
/// vf4-7 = a, vf8-11 = b, vf12-15 = result.
pub(crate) fn mesh_anim_ctor_2_mtx_mul(c: &mut Cpu, a: u32, b: u32, out: u32) {
    for i in 0..4u32 {
        c.lqc2(4 + i as usize, a.wrapping_add(0x10 * i));
    }
    for i in 0..4u32 {
        c.lqc2(8 + i as usize, b.wrapping_add(0x10 * i));
    }
    for row in 0..4u8 {
        let bv = 8 + row;
        c.vu0().mula(0b1111, 4, Src::Bc(bv, X));
        c.vu0().madda(0b1111, 5, Src::Bc(bv, Y));
        c.vu0().madda(0b1111, 6, Src::Bc(bv, Z));
        c.vu0().madd(0b1111, 12 + row, 7, Src::Bc(bv, W));
    }
    for i in 0..4u32 {
        c.sqc2(12 + i as usize, out.wrapping_add(0x10 * i));
    }
}

/// Copy a matrix through vf1-vf4.
pub(crate) fn mesh_anim_ctor_2_mtx_copy(c: &mut Cpu, from: u32, to: u32) {
    for i in 0..4u32 {
        c.lqc2(1 + i as usize, from.wrapping_add(0x10 * i));
    }
    for i in 0..4u32 {
        c.sqc2(1 + i as usize, to.wrapping_add(0x10 * i));
    }
}

/// One local bone matrix: the bone's bind matrix (bone at a2) with its
/// translation row scaled by the model scale (scratch 0x600), times
/// `parent` (the parent's local matrix, or the root), into the local
/// matrix at `dst` (via the product at a3 and the copy at t0). `from_root`
/// picks the original's FPU register order (f6/f7 swapped).
pub(crate) fn mesh_anim_ctor_2_bone(c: &mut Cpu, parent: u32, from_root: bool, dst: usize) {
    let s = sp(c);
    c.g[A0][0] = Addr(r32(c, A2).wrapping_add(MESH_ANIM_BONE_MTX)).lw(c);
    let bind = r32(c, A0);
    let (sx_reg, sy_reg) = if from_root { (6, 7) } else { (7, 6) };
    c.lwc1(sx_reg, s + 0x600);
    c.lwc1(sy_reg, s + 0x604);
    c.lwc1(5, s + 0x608);
    c.lwc1(4, s + 0x60c);
    // Rows 0-2 to the scratch matrix at 0x650 (through 0x690).
    c.lq(V0, bind);
    c.sq(V0, s + 0x690);
    c.sq(V0, s + 0x650);
    c.lq(V0, bind + 0x10);
    c.sq(V0, s + 0x690);
    c.sq(V0, s + 0x660);
    c.lq(V1, bind + 0x20);
    c.sq(V1, s + 0x690);
    c.sq(V1, s + 0x670);
    // Row 3 (translation) scaled lane by lane.
    c.lq(V0, bind + 0x30);
    c.sq(V0, s + 0x6a0);
    c.lwc1(1, s + 0x6a0);
    c.lwc1(2, s + 0x6a4);
    c.lwc1(3, s + 0x6a8);
    c.lwc1(0, s + 0x6ac);
    c.f[1] = (FpuF32(c.f[1]) * FpuF32(c.f[sx_reg])).0;
    c.f[2] = (FpuF32(c.f[2]) * FpuF32(c.f[sy_reg])).0;
    c.f[3] = (FpuF32(c.f[3]) * FpuF32(c.f[5])).0;
    c.f[0] = (FpuF32(c.f[0]) * FpuF32(c.f[4])).0;
    c.swc1(1, s + 0x690);
    c.swc1(2, s + 0x694);
    c.swc1(3, s + 0x698);
    c.swc1(0, s + 0x69c);
    c.lq(V0, s + 0x690);
    c.sq(V0, s + 0x680);
    let (t4, a3, t0) = (r32(c, T4), r32(c, A3), r32(c, T0));
    mesh_anim_ctor_2_mtx_mul(c, parent, t4, a3);
    mesh_anim_ctor_2_mtx_copy(c, a3, t0);
    let to = r32(c, dst);
    mesh_anim_ctor_2_mtx_copy(c, t0, to);
    let skel = r32(c, S5);
    c.g[V0][0] = Addr(skel + MESH_ANIM_SKEL_COUNT).lw(c);
}

/// Without owner bone matrices (s1 == sp): build the local matrices of
/// all bones on the stack, each from its parent's (or the root s2), with
/// the model's uniform scale. Leaves v0 = the bone count.
pub(crate) fn mesh_anim_ctor_2_local_matrices(c: &mut Cpu) {
    c.cycles += 2;
    let skel = r32(c, S5);
    if c.g[S1][0] != c.g[SP][0] {
        c.g[V0][0] = Addr(skel + MESH_ANIM_SKEL_COUNT).lw(c);
        return;
    }
    c.cycles += 12;
    let s = sp(c);
    c.g[V0][0] = Addr(r32(c, S3) + MESH_ANIM_MODEL).lw(c);
    c.g[AT][0] = 0x3f80_0000;
    c.mtc1(AT, 1);
    c.lwc1(0, r32(c, V0) + MESH_ANIM_NODE_SCALE);
    c.g[A2][0] = Addr(skel + MESH_ANIM_SKEL_BONES).lw(c);
    c.swc1(0, s + 0x608);
    c.swc1(1, s + 0x60c);
    c.swc1(0, s + 0x600);
    c.swc1(0, s + 0x604);
    c.g[V0][0] = Addr(skel + MESH_ANIM_SKEL_COUNT).lw(c);
    c.g[T3][0] = 0;
    if (c.g[V0][0] as i64) <= 0 {
        return;
    }
    c.cycles += 7;
    c.g[T5][0] = u64::MAX;
    c.g[T0][0] = sx(s + 0x610);
    c.g[A3][0] = sx(s + 0x6b0);
    c.g[T4][0] = sx(s + 0x650);
    c.g[T2][0] = c.g[SP][0];
    c.g[T1][0] = c.g[SP][0];
    loop {
        c.cycles += 3;
        c.g[A1][0] = Addr(r32(c, A2)).lw(c);
        let root = c.g[A1][0] == c.g[T5][0];
        c.g[A1][0] = sx(r32(c, A1) << 6);
        if !root {
            c.cycles += 77;
            c.g[A1][0] = addu(c.g[A1][0], c.g[SP][0]);
            let parent = r32(c, A1);
            mesh_anim_ctor_2_bone(c, parent, false, T1);
        } else {
            c.cycles += 75;
            let root_mtx = r32(c, S2);
            mesh_anim_ctor_2_bone(c, root_mtx, true, T2);
        }
        c.cycles += 6;
        c.g[T3][0] = sx(r32(c, T3).wrapping_add(1));
        c.g[T2][0] = sx(r32(c, T2).wrapping_add(0x40));
        c.g[T1][0] = sx(r32(c, T1).wrapping_add(0x40));
        c.g[V0][0] = ((c.g[T3][0] as i64) < (c.g[V0][0] as i64)) as u64;
        let more = c.g[V0][0] != 0;
        c.g[A2][0] = sx(r32(c, A2).wrapping_add(0x10));
        if !more {
            c.cycles += 1;
            let skel = r32(c, S5);
            c.g[V0][0] = Addr(skel + MESH_ANIM_SKEL_COUNT).lw(c);
            return;
        }
        if event_due(c) {
            deliver_event_here(c, 0x0035_1d70);
        }
    }
}

/// Split each bone matrix (s1, 0x40 apart) with `Mat4_ToPosQuat` into the
/// bind position (+0x3b0) and quaternion (+0x30) arrays.
pub(crate) fn mesh_anim_ctor_2_store_bind_pose(c: &mut Cpu) -> crate::call::Flow {
    c.cycles += 2;
    let count = c.g[V0][0];
    c.g[S2][0] = 0;
    if (count as i64) <= 0 {
        return Ok(());
    }
    c.cycles += 2;
    c.g[S0][0] = c.g[S3][0];
    loop {
        c.cycles += 13;
        c.g[A1][0] = c.g[S1][0];
        c.g[A0][0] = sx(sp(c) + MESH_ANIM_SCRATCH);
        call_ptr(c, 0x0031_b748, 0x0035_2014)?; // Mat4_ToPosQuat
        let s = sp(c);
        c.g[S2][0] = sx(r32(c, S2).wrapping_add(1));
        c.lq(V0, s + 0x600);
        c.g[S1][0] = sx(r32(c, S1).wrapping_add(0x40));
        c.lq(V1, s + 0x610);
        let slot = r32(c, S0);
        c.sq(V0, slot + MESH_ANIM_POSITIONS);
        c.sq(V1, slot + MESH_ANIM_QUATS);
        c.g[V0][0] = Addr(r32(c, S5) + MESH_ANIM_SKEL_COUNT).lw(c);
        c.g[V0][0] = ((c.g[S2][0] as i64) < (c.g[V0][0] as i64)) as u64;
        let more = c.g[V0][0] != 0;
        c.g[S0][0] = sx(slot.wrapping_add(0x10));
        if !more {
            return Ok(());
        }
        if event_due(c) {
            deliver_event_here(c, 0x0035_2008);
        }
    }
}

/// Tell the constructing owner (s6) we are attached: `owner->vt[1](3)`.
pub(crate) fn mesh_anim_ctor_2_notify_owner(c: &mut Cpu) -> crate::call::Flow {
    c.cycles += 2;
    c.g[A1][0] = 3;
    let owner = c.g[S6][0];
    if owner == 0 {
        return Ok(());
    }
    c.cycles += 5;
    c.g[V0][0] = Addr((owner as u32).wrapping_add(0xc)).lw(c);
    let vt = r32(c, V0);
    c.g[A0][0] = Addr(vt.wrapping_add(MESH_ANIM_OWNER_NOTIFY)).lh(c);
    c.g[V1][0] = Addr(vt.wrapping_add(MESH_ANIM_OWNER_NOTIFY + 4)).lw(c);
    c.g[A0][0] = addu(owner, c.g[A0][0]);
    let method = r32(c, V1);
    call_ptr(c, method, 0x0035_2058)
}

/// Copy a def xyz triple into the scratch quad (w = 0) and from there
/// (through v0) to `dst`.
pub(crate) fn mesh_anim_ctor_2_copy_xyz(c: &mut Cpu, from: u32, dst: u32, clear_w: bool) {
    let s = sp(c);
    c.lwc1(0, from);
    c.lwc1(1, from + 4);
    c.lwc1(2, from + 8);
    c.swc1(0, s + 0x600);
    c.swc1(1, s + 0x604);
    c.swc1(2, s + 0x608);
    if clear_w {
        Addr(s + 0x60c).sw(c, 0);
    }
    c.lq(V0, s + 0x600);
    if clear_w {
        Addr(s + 0x60c).sw(c, 0);
    }
    c.sq(V0, dst);
}

/// The two def vectors (+0x390, +0x3a0); with a source, the second one
/// gets `src->v * |src->s| * def->fC` added (VU0).
pub(crate) fn mesh_anim_ctor_2_def_vectors(c: &mut Cpu) {
    c.cycles += 19;
    let this = r32(c, S3);
    let def = r32(c, S4);
    mesh_anim_ctor_2_copy_xyz(c, def + MESH_ANIM_DEF_VEC_A, this + MESH_ANIM_VEC_A, true);
    mesh_anim_ctor_2_copy_xyz(c, def + MESH_ANIM_DEF_VEC_B, this + MESH_ANIM_VEC_B, false);
    let src = r32(c, S7);
    if c.g[S7][0] == 0 {
        return;
    }
    c.cycles += 21;
    let s = sp(c);
    c.lwc1(0, src + 0x30);
    c.f[0] = FpuF32(c.f[0]).abs().0;
    c.mfc1(V1, 0);
    c.lqc2(4, src + 0x10);
    c.qmtc2(V1, 3);
    c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
    c.sqc2(5, s + 0x620);
    c.lq(V0, s + 0x620);
    c.lwc1(0, def + MESH_ANIM_DEF_SRC_SCALE);
    c.sq(V0, s + 0x610);
    c.mfc1(V1, 0);
    c.lqc2(4, s + 0x610);
    c.qmtc2(V1, 3);
    c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
    c.sqc2(5, s + 0x620);
    c.lq(V0, s + 0x620);
    c.sq(V0, s + 0x600);
    c.lqc2(3, this + MESH_ANIM_VEC_B);
    c.lqc2(4, s + 0x600);
    c.vu0().add(0b1111, 5, 3, Src::Vec(4));
    c.sqc2(5, this + MESH_ANIM_VEC_B);
}

/// `MeshAnim* MeshAnim_ctor_2(MeshAnim* self, int list, Node* model,
/// MeshAnimDef* def, Source* src, Owner* owner)` (0x351b40): builds the
/// world object (kind 0xb), installs the MeshAnim vtable, copies the def's
/// parameters (the spin is `def->angle` in degrees per second turned into
/// radians per tick), computes every bone's bind matrix (from the owner's
/// bone matrices when it provides them, otherwise the skeleton's bind
/// matrices chained from the root and scaled by the model scale) and
/// stores them as positions and quaternions, notifies the owner, sets the
/// two def vectors (the second pushed along the source), updates the model
/// flags and randomises the nodes. Returns `self`.
pub fn mesh_anim_ctor_2(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 24;
        let frame = Frame::open(c, MESH_ANIM_FRAME);
        frame.save(c, S4, 0x730);
        frame.save(c, S3, 0x740);
        c.g[S4][0] = c.g[A3][0];
        frame.save(c, S6, 0x710);
        c.g[S3][0] = c.g[A0][0];
        frame.save(c, S7, 0x700);
        c.g[A3][0] = c.g[A2][0];
        frame.save(c, S0, 0x770);
        frame.save(c, S1, 0x760);
        c.g[S7][0] = c.g[T0][0];
        frame.save(c, S2, 0x750);
        c.g[S6][0] = c.g[T1][0];
        frame.save(c, S5, 0x720);
        c.g[A2][0] = 0xb;
        frame.save_ra(c, 0x6f0);
        frame.save_fpr(c, 20, 0x780);
        Callee {
            addr: 0x0034_fb00,
            f: ee::s11::WorldObj_ctor,
        }
        .call(c, 0x0035_1b88)?;

        // Vtable, then the (empty) constructors of the bone vector arrays.
        let this = r32(c, S3);
        c.g[A0][0] = u64::MAX;
        c.g[V0][0] = sx(MESH_ANIM_VTABLE);
        c.g[V1][0] = 0x17;
        Addr(this + MESH_ANIM_VT).sw(c, sx(MESH_ANIM_VTABLE));
        mesh_anim_ctor_2_countdown(c, 0x0035_1ba0, |c| c.g[V0][0] = 0x17);

        // Copied def parameters; the spin per tick.
        c.cycles += 25;
        let def = r32(c, S4);
        c.g[A0][0] = Addr(def + MESH_ANIM_DEF_F4).lw(c);
        c.g[V1][0] = u64::MAX;
        c.g[V0][0] = 0x17;
        let f4 = c.g[A0][0];
        Addr(this + MESH_ANIM_F6B0).sw(c, f4);
        let gp = r32(c, GP);
        c.lwc1(2, gp.wrapping_sub(0x2a8c)); // degrees to radians
        c.lwc1(0, def + MESH_ANIM_DEF_F10);
        c.swc1(0, this + MESH_ANIM_F1C);
        c.lwc1(1, def + MESH_ANIM_DEF_F30);
        c.swc1(1, this + MESH_ANIM_F24);
        c.lwc1(0, def + MESH_ANIM_DEF_F8);
        c.swc1(0, this + MESH_ANIM_F6B4);
        c.lwc1(20, def + MESH_ANIM_DEF_ANGLE);
        c.f[20] = (FpuF32(c.f[20]) * FpuF32(c.f[2])).0;
        call_ptr(c, 0x002d_1c70, 0x0035_1c04)?; // World_GetSecondsPerTick
        let this = r32(c, S3);
        c.g[V0][0] = Addr(this + MESH_ANIM_MODEL).lw(c);
        c.g[A0][0] = u64::MAX;
        c.f[20] = (FpuF32(c.f[20]) * FpuF32(c.f[0])).0;
        c.g[V1][0] = 0x17;
        c.swc1(20, this + MESH_ANIM_SPIN);
        c.g[S5][0] = Addr(r32(c, V0) + MESH_ANIM_NODE_SKEL).lw(c);
        mesh_anim_ctor_2_countdown(c, 0x0035_1c20, |c| c.g[S1][0] = c.g[SP][0]);

        // Bone matrices: the owner's, or local ones built on the stack.
        mesh_anim_ctor_2_pick_owner(c)?;
        mesh_anim_ctor_2_owner_matrices(c)?;
        mesh_anim_ctor_2_local_matrices(c);
        mesh_anim_ctor_2_store_bind_pose(c)?;
        mesh_anim_ctor_2_notify_owner(c)?;
        mesh_anim_ctor_2_def_vectors(c);

        // Model flags: clear 2 and 0x60, set 4.
        c.cycles += 28;
        let this = r32(c, S3);
        c.g[A2][0] = Addr(this + MESH_ANIM_MODEL).lw(c);
        c.g[V1][0] = 0xffff_ffff_ffff_fffd;
        c.g[A1][0] = 0xffff_ffff_ffff_ff9f;
        let node = r32(c, A2);
        c.g[V0][0] = Addr(node + MESH_ANIM_NODE_FLAGS).lw(c);
        c.g[A0][0] = c.g[S3][0];
        c.g[V0][0] = (c.g[V0][0] & c.g[V1][0]) | 4;
        let flags = c.g[V0][0];
        Addr(node + MESH_ANIM_NODE_FLAGS).sw(c, flags);
        c.g[V1][0] = Addr(this + MESH_ANIM_MODEL).lw(c);
        let node = r32(c, V1);
        c.g[V0][0] = Addr(node + MESH_ANIM_NODE_FLAGS).lw(c);
        c.g[V0][0] &= c.g[A1][0];
        let flags = c.g[V0][0];
        Addr(node + MESH_ANIM_NODE_FLAGS).sw(c, flags);
        Callee {
            addr: 0x0035_2230,
            f: ee::s11::MeshAnim_RandomizeNodes,
        }
        .call(c, 0x0035_2134)?;

        c.g[V0][0] = c.g[S3][0];
        frame.restore(c, S0, 0x770);
        frame.restore(c, S1, 0x760);
        frame.restore(c, S2, 0x750);
        frame.restore(c, S3, 0x740);
        frame.restore(c, S4, 0x730);
        frame.restore(c, S5, 0x720);
        frame.restore(c, S6, 0x710);
        frame.restore(c, S7, 0x700);
        frame.restore_ra(c, 0x6f0);
        frame.restore_fpr(c, 20, 0x780);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// MeshAnim_RandomizeNodes (0x352230)

/// The debris/mesh-anim instance: model at +0x18, spin scale at +0x20, the
/// per-axis spin array at +0x330, the per-axis (normalized) axes at +0x1b0,
/// vmax[3] at +0x390, vbase at +0x3a0 and the per-axis velocities at +0x530.
pub(crate) const MESH_MODEL: u32 = 0x18;

pub(crate) const MESH_SPIN_SCALE: u32 = 0x20;

pub(crate) const MESH_AXIS: u32 = 0x1b0;

pub(crate) const MESH_SPIN: u32 = 0x330;

pub(crate) const MESH_VMAX: u32 = 0x390;

pub(crate) const MESH_VBASE: u32 = 0x3a0;

pub(crate) const MESH_VEL: u32 = 0x530;

/// The model's node-list header (+0x80); its +4 is the node count.
pub(crate) const MESH_NODE_LIST: u32 = 0x80;

pub(crate) const MESH_NODE_COUNT: u32 = 0x4;

/// The frame-rate struct `D_004A5B64` at `gp + 0x2a74`: the per-frame divisor
/// at +0x10 and the velocity scale at +0x14.
pub(crate) const MESH_FRAME_RATE_GP: u32 = 0x2a74;

/// `Rand_NextMain` / `BXrand` (0x3177f0).
pub(crate) const MESH_RAND: u32 = 0x0031_77f0;

/// `void MeshAnim_RandomizeNodes(MeshAnim* self)` (0x352230): for every node
/// of the model, give the debris a random spin (`spinScale * rand[0.5,1)`)
/// and a random unit axis (`rand[-1,1)` in each of x, y, z, normalized); then
/// for every node give it a velocity: `vbase * scale` plus a random
/// `[-vmax, vmax) / frameCount` in each axis. Frame 0xd0 (s0-s6, f20-f24).
pub fn mesh_anim_randomize_nodes(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 20;
        let frame = Frame::open(c, 0xd0);
        frame.save(c, S2, 0x70);
        frame.save(c, S5, 0x40);
        c.g[S2][0] = c.g[A0][0];
        frame.save(c, S0, 0x90);
        frame.save(c, S1, 0x80);
        frame.save(c, S3, 0x60);
        frame.save(c, S4, 0x50);
        frame.save(c, S6, 0x30);
        frame.save_ra(c, 0x20);
        frame.save_fpr(c, 24, 0xc0);
        frame.save_fpr(c, 23, 0xb8);
        frame.save_fpr(c, 22, 0xb0);
        frame.save_fpr(c, 21, 0xa8);
        frame.save_fpr(c, 20, 0xa0);
        c.g[V0][0] = Addr(r32(c, S2).wrapping_add(MESH_MODEL)).lw(c);
        c.g[S6][0] = Addr(r32(c, V0).wrapping_add(MESH_NODE_LIST)).lw(c);
        c.g[V1][0] = Addr(r32(c, S6).wrapping_add(MESH_NODE_COUNT)).lw(c);
        let no_nodes = (c.g[V1][0] as i64) <= 0;
        c.g[S5][0] = 0;
        if !no_nodes {
            // f24 = 0.5, f22 = 1.0, f23 = -1.0; s1 = 23-bit mask, s4 = 1.0f.
            c.cycles += 12;
            c.g[S1][0] = 0x7f_0000;
            c.g[AT][0] = 0x3f00_0000;
            c.mtc1(AT, 24);
            c.g[AT][0] = 0x3f80_0000;
            c.mtc1(AT, 22);
            c.g[S1][0] |= 0xffff;
            c.g[AT][0] = 0xffff_ffff_bf80_0000;
            c.mtc1(AT, 23);
            c.g[S4][0] = 0x3f80_0000;
            c.g[S0][0] = c.g[S2][0];
            c.g[S3][0] = sx(r32(c, S2).wrapping_add(MESH_SPIN));
            loop {
                c.cycles += 56;
                c.g[S5][0] = sx(r32(c, S5).wrapping_add(1));
                call_ptr(c, MESH_RAND, 0x0035_22b8)?;
                // spin[i] = spinScale * (0.5 + 0.5 * rand[0,1)).
                c.g[V0][0] &= c.g[S1][0];
                c.lwc1(1, r32(c, S2).wrapping_add(MESH_SPIN_SCALE));
                c.g[V0][0] |= c.g[S4][0];
                c.mtc1(V0, 2);
                c.sub_s(0, 2, 22);
                c.mul_s(0, 0, 24);
                c.add_s(0, 0, 24);
                c.mul_s(1, 1, 0);
                c.swc1(1, r32(c, S3));
                call_ptr(c, MESH_RAND, 0x0035_22e0)?;
                c.g[S3][0] = sx(r32(c, S3).wrapping_add(4));
                // y = 2 * rand[0,1) - 1.
                c.g[V0][0] &= c.g[S1][0];
                c.g[V0][0] |= c.g[S4][0];
                c.mtc1(V0, 3);
                c.sub_s(21, 3, 22);
                c.add_s(21, 21, 21);
                c.add_s(21, 21, 23);
                call_ptr(c, MESH_RAND, 0x0035_2300)?;
                // z.
                c.g[V0][0] &= c.g[S1][0];
                c.g[V0][0] |= c.g[S4][0];
                c.mtc1(V0, 0);
                c.sub_s(20, 0, 22);
                c.add_s(20, 20, 20);
                c.add_s(20, 20, 23);
                call_ptr(c, MESH_RAND, 0x0035_231c)?;
                // x; the vector goes to the stack in (y, z, x, 0) order.
                c.g[V0][0] &= c.g[S1][0];
                c.swc1(21, r32(c, SP));
                c.g[V0][0] |= c.g[S4][0];
                c.swc1(20, r32(c, SP).wrapping_add(4));
                c.mtc1(V0, 1);
                c.sw(r32(c, SP).wrapping_add(0xc), 0);
                c.sub_s(0, 1, 22);
                c.add_s(0, 0, 0);
                c.add_s(0, 0, 23);
                c.swc1(0, r32(c, SP).wrapping_add(8));
                c.lq(2, r32(c, SP));
                c.sq(2, r32(c, S0).wrapping_add(MESH_AXIS));
                // Normalize on VU0 and store back.
                c.lqc2(3, r32(c, S0).wrapping_add(MESH_AXIS));
                c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
                c.vu0().mul(0b1111, 4, 3, Src::Vec(3));
                c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
                c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
                c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
                c.vu0().rsqrt(0, 3, 4, 0);
                c.vu0().waitq();
                c.vu0().mul(0b1111, 5, 3, Src::Q);
                c.sqc2(5, r32(c, SP).wrapping_add(0x10));
                c.lq(2, r32(c, SP).wrapping_add(0x10));
                c.sq(2, r32(c, S0).wrapping_add(MESH_AXIS));
                c.sq(2, r32(c, SP));
                c.g[V0][0] = Addr(r32(c, S6).wrapping_add(MESH_NODE_COUNT)).lw(c);
                c.g[V0][0] = ((c.g[S5][0] as i64) < (c.g[V0][0] as i64)) as u64;
                let more = c.g[V0][0] != 0;
                c.g[S0][0] = sx(r32(c, S0).wrapping_add(0x10));
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x0035_22b0);
                }
            }
        }
        // Velocities.
        c.cycles += 3;
        c.g[V0][0] = Addr(r32(c, S6).wrapping_add(MESH_NODE_COUNT)).lw(c);
        let no_nodes = (c.g[V0][0] as i64) <= 0;
        c.g[S3][0] = 0;
        if !no_nodes {
            c.cycles += 7;
            c.g[S1][0] = 0x7f_0000;
            c.g[AT][0] = 0x3f80_0000;
            c.mtc1(AT, 23);
            c.g[S1][0] |= 0xffff;
            c.g[S4][0] = 0x3f80_0000;
            c.g[S0][0] = c.g[S2][0];
            loop {
                // vx = -vmax[0] .. vmax[0], scaled to a per-frame step.
                c.cycles += 16;
                c.lwc1(20, r32(c, S2).wrapping_add(MESH_VMAX));
                call_ptr(c, MESH_RAND, 0x0035_23c0)?;
                c.g[A0][0] = Addr((c.g[GP][0] as u32).wrapping_add(MESH_FRAME_RATE_GP)).lw(c);
                c.g[V0][0] &= c.g[S1][0];
                c.g[V0][0] |= c.g[S4][0];
                c.lwc1(0, r32(c, A0).wrapping_add(0x10));
                c.cvt_s_w(0, 0);
                c.mtc1(V0, 2);
                c.div_s(0, 23, 0);
                c.sub_s(1, 2, 23);
                c.mul_s(20, 20, 1);
                c.mul_s(22, 20, 0);
                call_ptr(c, MESH_RAND, 0x0035_23ec)?;
                c.g[V0][0] &= 1;
                if c.g[V0][0] != 0 {
                    c.neg_s(22, 22);
                }
                // vy.
                c.cycles += 16;
                c.lwc1(20, r32(c, S2).wrapping_add(MESH_VMAX + 4));
                call_ptr(c, MESH_RAND, 0x0035_2400)?;
                c.g[A0][0] = Addr((c.g[GP][0] as u32).wrapping_add(MESH_FRAME_RATE_GP)).lw(c);
                c.g[V0][0] &= c.g[S1][0];
                c.g[V0][0] |= c.g[S4][0];
                c.lwc1(0, r32(c, A0).wrapping_add(0x10));
                c.cvt_s_w(0, 0);
                c.mtc1(V0, 3);
                c.div_s(0, 23, 0);
                c.sub_s(1, 3, 23);
                c.mul_s(20, 20, 1);
                c.mul_s(21, 20, 0);
                call_ptr(c, MESH_RAND, 0x0035_242c)?;
                c.g[V0][0] &= 1;
                if c.g[V0][0] != 0 {
                    c.neg_s(21, 21);
                }
                // vz, then vel[j] = vbase * scale + (vx, vy, vz, 0).
                c.cycles += 34;
                c.lwc1(20, r32(c, S2).wrapping_add(MESH_VMAX + 8));
                c.g[S3][0] = sx(r32(c, S3).wrapping_add(1));
                call_ptr(c, MESH_RAND, 0x0035_2444)?;
                c.g[V1][0] = Addr((c.g[GP][0] as u32).wrapping_add(MESH_FRAME_RATE_GP)).lw(c);
                c.g[V0][0] &= c.g[S1][0];
                c.g[V0][0] |= c.g[S4][0];
                c.lwc1(1, r32(c, V1).wrapping_add(0x10));
                c.cvt_s_w(1, 1);
                c.lwc1(0, r32(c, V1).wrapping_add(0x14));
                c.mtc1(V0, 3);
                c.mfc1(V1, 0);
                c.lqc2(4, r32(c, S2).wrapping_add(MESH_VBASE));
                c.qmtc2(V1, 3);
                c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                c.sqc2(5, r32(c, SP).wrapping_add(0x10));
                c.lq(2, r32(c, SP).wrapping_add(0x10));
                c.sub_s(2, 3, 23);
                c.div_s(1, 23, 1);
                c.sq(2, r32(c, SP));
                c.sq(2, r32(c, S0).wrapping_add(MESH_VEL));
                c.mul_s(20, 20, 2);
                c.swc1(22, r32(c, SP));
                c.swc1(21, r32(c, SP).wrapping_add(4));
                c.sw(r32(c, SP).wrapping_add(0xc), 0);
                c.mul_s(20, 20, 1);
                c.swc1(20, r32(c, SP).wrapping_add(8));
                c.lqc2(3, r32(c, S0).wrapping_add(MESH_VEL));
                c.lqc2(4, r32(c, SP));
                c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                c.sqc2(5, r32(c, S0).wrapping_add(MESH_VEL));
                c.g[V0][0] = Addr(r32(c, S6).wrapping_add(MESH_NODE_COUNT)).lw(c);
                c.g[V0][0] = ((c.g[S3][0] as i64) < (c.g[V0][0] as i64)) as u64;
                let more = c.g[V0][0] != 0;
                c.g[S0][0] = sx(r32(c, S0).wrapping_add(0x10));
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x0035_23b8);
                }
            }
        }
        c.cycles += 15;
        frame.restore(c, S0, 0x90);
        frame.restore(c, S1, 0x80);
        frame.restore(c, S2, 0x70);
        frame.restore(c, S3, 0x60);
        frame.restore(c, S4, 0x50);
        frame.restore(c, S5, 0x40);
        frame.restore(c, S6, 0x30);
        frame.restore_ra(c, 0x20);
        frame.restore_fpr(c, 24, 0xc0);
        frame.restore_fpr(c, 23, 0xb8);
        frame.restore_fpr(c, 22, 0xb0);
        frame.restore_fpr(c, 21, 0xa8);
        frame.restore_fpr(c, 20, 0xa0);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// IntersectInfo_Clear (0x3513d0)

/// `void IntersectInfo_Clear(IntersectInfo* self)` (0x3513d0): zero the two
/// 0x40-byte blocks (at +0 and +0x44) with `MEM_fill` and the word between
/// them (+0x40). Frame 0x20 (s0 = self).
pub fn intersect_info_clear(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 16;
        let frame = Frame::open(c, 0x20);
        c.g[A1][0] = 0;
        frame.save(c, S0, 0x10);
        c.g[A2][0] = 0x40;
        frame.save_ra(c, 0);
        c.g[S0][0] = c.g[A0][0];
        call_ptr(c, 0x003e_6448, 0x0035_13ec)?;
        c.g[A0][0] = sx(r32(c, S0).wrapping_add(0x44));
        c.g[A1][0] = 0;
        c.g[A2][0] = 0x40;
        call_ptr(c, 0x003e_6448, 0x0035_13fc)?;
        Addr(r32(c, S0).wrapping_add(0x40)).sw(c, 0);
        frame.restore(c, S0, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

/// Object vtable pointer offset (all `WorldObj`-derived classes).
pub(crate) const OC339_OBJ_VTABLE: u32 = 0xc;

// ---------------------------------------------------------------------------
// MeshAnim_v01 (0x352208)

/// The `MeshAnim` vtable (`0x490000 - 0x928`).
pub(crate) const MESH_ANIM_VTABLE_ADDR: u32 = 0x0048_f6d8;

pub(crate) const MESH_ANIM_BASE_DTOR: Callee = Callee {
    addr: 0x0034_fbf0,
    f: ee::s11::WorldObj_dtor,
};

/// `MeshAnim::~MeshAnim(MeshAnim* self, int flags)` (0x352208): restore the
/// `MeshAnim` vtable, then run the `WorldObj` destructor.
pub fn mesh_anim_v01(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 10;
        let frame = Frame::open(c, 0x10);
        c.g[V0][0] = 0x0049_0000;
        frame.save_ra(c, 0);
        c.g[V1][0] = c.g[A0][0];
        c.g[V0][0] = sx(MESH_ANIM_VTABLE_ADDR);
        c.sw(r32(c, V1).wrapping_add(OC339_OBJ_VTABLE), c.g[V0][0]);
        MESH_ANIM_BASE_DTOR.call(c, 0x0035_2224)?;
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

/// `void InstancesMan_CopyInstance(InstancesMan* self, Instance* dst, Instance*
/// src)` (0x351270): copy the 0xa0-byte instance (`EA_MemCopy(dst, src,
/// 0xa0)`) but keep `dst`'s own `+0x78` field, and flag the copy (`+8 |=
/// 0x2000`).
pub fn instances_man_copy_instance(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 19;
        let frame = Frame::open(c, 0x30);
        frame.save(c, S0, 0x20);
        c.g[S0][0] = c.g[A1][0];
        frame.save_ra(c, 0);
        frame.save(c, S1, 0x10);
        c.g[A1][0] = c.g[A2][0];
        c.g[S1][0] = c.lw(oc429_at(c.g[S0][0], 0x78));
        c.g[A0][0] = c.g[S0][0];
        c.g[A2][0] = 0xa0;
        call_ptr(c, 0x003e_6574, 0x0035_1298)?; // EA_MemCopy
        c.g[V0][0] = c.lw(oc429_at(c.g[S0][0], 0x8));
        c.sw(oc429_at(c.g[S0][0], 0x78), c.g[S1][0]);
        c.g[V0][0] |= 0x2000;
        frame.restore(c, S1, 0x10);
        c.sw(oc429_at(c.g[S0][0], 0x8), c.g[V0][0]);
        frame.restore(c, S0, 0x20);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

pub(crate) const WORLD_OBJ_REPLACE_DEAD_CALLEE: Callee = Callee {
    addr: 0x0034_fe28,
    f: ee::s11::f_0034fe28,
};

pub(crate) const WORLD_OBJ_CTOR_2_CALLEE: Callee = Callee {
    addr: 0x0034_fb90,
    f: ee::s11::f_0034fb90,
};

pub(crate) const INTERSECT_INFO_CLEAR_CALLEE: Callee = Callee {
    addr: 0x0035_13d0,
    f: ee::s11::f_003513d0,
};

pub(crate) const INTERSECT_INFO_SET_SOURCE_CALLEE: Callee = Callee {
    addr: 0x0035_1398,
    f: ee::s11::f_00351398,
};

pub(crate) const INTERSECT_INFO_EVALUATE_CALLEE: Callee = Callee {
    addr: 0x0035_1538,
    f: ee::s11::f_00351538,
};

pub(crate) const INTERSECT_INFO_EVALUATE_MATRIX_CALLEE: Callee = Callee {
    addr: 0x0035_1800,
    f: ee::s11::f_00351800,
};

pub(crate) const INTERSECT_INFO_CTOR_CALLEE: Callee = Callee {
    addr: 0x0035_1330,
    f: ee::s11::f_00351330,
};

pub(crate) const INTERSECT_INFO_EVALUATE_CHANNELS_CALLEE: Callee = Callee {
    addr: 0x0035_1a60,
    f: ee::s11::f_00351a60,
};

/// `void IntersectInfo_EvaluateChannels(IntersectInfo *self)` (0x351a60):
/// evaluate the intersect channels through `IntersectInfo_Evaluate`.
pub fn intersect_info_evaluate_channels(c: &mut Cpu) {
    tail_wrapper(
        c,
        None,
        Target::Direct(INTERSECT_INFO_EVALUATE_CALLEE),
        0x0035_1a70,
    );
}

/// `void IntersectInfo_SaveChannels(IntersectInfo *self, Obj **a1)` (0x351410):
/// call the hook at `*(*a1 + 0xc)` with `a0 = a1 + lh(*a1 + 8)`, `a1 = self`,
/// `a2 = 0x40`.
pub fn intersect_info_save_channels(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 13;
        let frame = Frame::open(c, 0x10);
        c.g[A3][0] = c.g[A1][0];
        frame.save_ra(c, 0);
        c.g[A1][0] = c.g[A0][0];
        c.g[A2][0] = 0x40;
        c.g[V1][0] = Addr(c.g[A3][0] as u32).lw(c);
        c.g[A0][0] = Addr((c.g[V1][0] as u32).wrapping_add(0x8)).lh(c);
        c.g[V0][0] = Addr((c.g[V1][0] as u32).wrapping_add(0xc)).lw(c);
        let target = c.g[V0][0] as u32;
        c.g[A0][0] = sx((c.g[A3][0] as u32).wrapping_add(c.g[A0][0] as u32));
        call_ptr(c, target, 0x0035_1438)?;
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

/// `void IntersectInfo_LoadChannels(IntersectInfo *self, Obj **a1)` (0x351448):
/// the load twin of [`intersect_info_save_channels`], with the hook at
/// `*(*a1 + 0x14)` and `a0 = a1 + lh(*a1 + 0x10)`.
pub fn intersect_info_load_channels(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 13;
        let frame = Frame::open(c, 0x10);
        c.g[A3][0] = c.g[A1][0];
        frame.save_ra(c, 0);
        c.g[A1][0] = c.g[A0][0];
        c.g[A2][0] = 0x40;
        c.g[V1][0] = Addr(c.g[A3][0] as u32).lw(c);
        c.g[A0][0] = Addr((c.g[V1][0] as u32).wrapping_add(0x10)).lh(c);
        c.g[V0][0] = Addr((c.g[V1][0] as u32).wrapping_add(0x14)).lw(c);
        let target = c.g[V0][0] as u32;
        c.g[A0][0] = sx((c.g[A3][0] as u32).wrapping_add(c.g[A0][0] as u32));
        call_ptr(c, target, 0x0035_1470)?;
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

/// `void IntersectInfo_ctor(IntersectInfo *self, float r)` (0x351330): clear,
/// set the source, then evaluate, with `r` kept in f20 across the calls
/// (and passed again to the evaluation in f12).
pub fn intersect_info_ctor(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 25;
        let frame = Frame::open(c, 0x40);
        c.g[V0][0] = sx(0x0049_0000u32.wrapping_add(0xaf0));
        frame.save(c, S0, 0x20);
        frame.save(c, S1, 0x10);
        c.g[S0][0] = c.g[A0][0];
        frame.save_ra(c, 0);
        c.g[S1][0] = c.g[A1][0];
        frame.save_fpr(c, 20, 0x30);
        let vt = c.g[V0][0];
        Addr((c.g[S0][0] as u32).wrapping_add(0x84)).sw(c, vt);
        c.f[20] = c.f[12];
        c.g[RA][0] = sx(0x0035_1360);
        INTERSECT_INFO_CLEAR_CALLEE.call(c, 0x0035_1360)?;
        c.g[A1][0] = c.g[S1][0];
        c.g[A0][0] = c.g[S0][0];
        INTERSECT_INFO_SET_SOURCE_CALLEE.call(c, 0x0035_136c)?;
        c.f[12] = c.f[20];
        c.g[A0][0] = c.g[S0][0];
        INTERSECT_INFO_EVALUATE_CALLEE.call(c, 0x0035_1378)?;
        c.g[V0][0] = c.g[S0][0];
        frame.restore(c, S1, 0x10);
        frame.restore(c, S0, 0x20);
        frame.restore_ra(c, 0);
        frame.restore_fpr(c, 20, 0x30);
        frame.close(c);
        Ok(())
    })
}

/// `void IntersectInfo_ctor_2(IntersectInfo *self, Obj *o, float r)` (0x351480):
/// the plain constructor, then copy the 64-byte default matrix from
/// 0x4ff1a0 into `self+0x90` (VU0 quadwords), store `o` at `+0x40`, and
/// evaluate the matrix.
pub fn intersect_info_ctor_2(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 34;
        let frame = Frame::open(c, 0x40);
        frame.save(c, S0, 0x20);
        frame.save(c, S1, 0x10);
        c.g[S0][0] = c.g[A0][0];
        frame.save_fpr(c, 20, 0x30);
        c.g[S1][0] = c.g[A1][0];
        frame.save_ra(c, 0);
        c.f[20] = c.f[12];
        c.g[RA][0] = sx(0x0035_14a4);
        INTERSECT_INFO_CTOR_CALLEE.call(c, 0x0035_14a4)?;
        c.g[V1][0] = sx(0x0049_0000u32.wrapping_add(0xad0));
        c.g[A0][0] = sx(0x0050_0000u32.wrapping_sub(0xe60));
        let vt = c.g[V1][0];
        Addr((c.g[S0][0] as u32).wrapping_add(0x84)).sw(c, vt);
        c.g[V0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x90));
        let src = c.g[A0][0] as u32;
        let dst = c.g[V0][0] as u32;
        c.lqc2(1, src);
        c.lqc2(2, src.wrapping_add(0x10));
        c.lqc2(3, src.wrapping_add(0x20));
        c.lqc2(4, src.wrapping_add(0x30));
        c.sqc2(1, dst);
        c.sqc2(2, dst.wrapping_add(0x10));
        c.sqc2(3, dst.wrapping_add(0x20));
        c.sqc2(4, dst.wrapping_add(0x30));
        let owner = c.g[S1][0];
        Addr((c.g[S0][0] as u32).wrapping_add(0x40)).sw(c, owner);
        c.f[12] = c.f[20];
        c.g[A0][0] = c.g[S0][0];
        INTERSECT_INFO_EVALUATE_MATRIX_CALLEE.call(c, 0x0035_14ec)?;
        c.g[V0][0] = c.g[S0][0];
        frame.restore(c, S1, 0x10);
        frame.restore(c, S0, 0x20);
        frame.restore_ra(c, 0);
        frame.restore_fpr(c, 20, 0x30);
        frame.close(c);
        Ok(())
    })
}

/// `void IntersectInfo_ctor_3(IntersectInfo *self, float r)` (0x351a10): the
/// plain constructor, then store the 0x490ab0 table pointer at `+0x84` and
/// evaluate the channels.
pub fn intersect_info_ctor_3(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 19;
        let frame = Frame::open(c, 0x30);
        frame.save(c, S0, 0x10);
        frame.save_fpr(c, 20, 0x20);
        c.g[S0][0] = c.g[A0][0];
        frame.save_ra(c, 0);
        c.g[RA][0] = sx(0x0035_1a2c);
        c.f[20] = c.f[12];
        INTERSECT_INFO_CTOR_CALLEE.call(c, 0x0035_1a2c)?;
        c.g[V1][0] = sx(0x0049_0000u32.wrapping_add(0xab0));
        c.f[12] = c.f[20];
        c.g[A0][0] = c.g[S0][0];
        let table = c.g[V1][0];
        Addr((c.g[S0][0] as u32).wrapping_add(0x84)).sw(c, table);
        INTERSECT_INFO_EVALUATE_CHANNELS_CALLEE.call(c, 0x0035_1a44)?;
        c.g[V0][0] = c.g[S0][0];
        frame.restore_ra(c, 0);
        frame.restore(c, S0, 0x10);
        frame.restore_fpr(c, 20, 0x20);
        frame.close(c);
        Ok(())
    })
}

/// `void MeshAnim_ctor(MeshAnim *self, Obj **a2)` (0x352168): run the
/// world-object constructor, store the vtable word at `+0xc`, count down 24
/// steps (no effect), call the hook at `*(*a2 + 0x14)` with
/// `a0 = a2 + lh(*a2 + 0x10)`, and set the float at `self+0x1c` to -1.0.
pub fn mesh_anim_ctor(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 12;
        let frame = Frame::open(c, 0x30);
        frame.save(c, S0, 0x20);
        frame.save(c, S1, 0x10);
        c.g[S0][0] = c.g[A0][0];
        frame.save_ra(c, 0);
        c.g[S1][0] = c.g[A2][0];
        WORLD_OBJ_CTOR_2_CALLEE.call(c, 0x0035_2184)?;
        c.g[V0][0] = sx(0x0049_0000u32.wrapping_sub(0x928));
        c.g[A0][0] = u64::MAX;
        let vt = c.g[V0][0];
        Addr((c.g[S0][0] as u32).wrapping_add(0xc)).sw(c, vt);
        c.g[V1][0] = 0x17;
        loop {
            c.cycles += 7;
            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(1));
            let more = c.g[V1][0] != c.g[A0][0];
            c.g[V0][0] = 0x17;
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0035_2198);
            }
        }
        c.cycles += 21;
        c.g[A2][0] = Addr(c.g[S1][0] as u32).lw(c);
        c.g[A1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1c));
        c.g[V1][0] = u64::MAX;
        c.g[A0][0] = Addr(c.g[A2][0] as u32).off(0x10).lh(c);
        c.g[V0][0] = Addr(c.g[A2][0] as u32).off(0x14).lw(c);
        c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
        let target = c.g[V0][0] as u32;
        c.g[A2][0] = 0xc;
        call_ptr(c, target, 0x0035_21e4)?;
        c.g[AT][0] = 0xffff_ffff_bf80_0000;
        c.f[0] = 0xbf80_0000;
        c.g[V0][0] = c.g[S0][0];
        let bits = c.f[0];
        Addr((c.g[S0][0] as u32).wrapping_add(0x1c)).write_u32(c, bits);
        frame.restore(c, S1, 0x10);
        frame.restore(c, S0, 0x20);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

/// `void MeshAnim_Kill(MeshAnim *self)` (0x352780): when `self+0x6b0` is set,
/// rewrite the flags word at `+8` of the block at `self+0x18` (keep the
/// masked bits, or in the sign-extended high half, then set bit 1), and if
/// `self` is non-null call the hook at `*(self+0xc)`; when it is clear,
/// replace the node with a dead one.
pub fn mesh_anim_kill_2(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 6;
        let frame = Frame::open(c, 0x10);
        c.g[A2][0] = c.g[A0][0];
        frame.save_ra(c, 0);
        c.g[V0][0] = Addr(c.g[A2][0] as u32).off(0x6b0).lw(c);
        if c.g[V0][0] != 0 {
            c.cycles += 16;
            c.g[A1][0] = Addr(c.g[A2][0] as u32).off(0x18).lw(c);
            c.g[V1][0] = 0xffff_ffff_ffff_0300;
            c.g[V0][0] = Addr(c.g[A1][0] as u32).off(0x8).lw(c);
            let mask = c.g[V1][0];
            c.g[V0][0] &= mask;
            let v = c.g[V0][0];
            Addr(c.g[A1][0] as u32).off(0x8).sw(c, v);
            c.g[A0][0] = Addr(c.g[A2][0] as u32).off(0x18).lw(c);
            c.g[V0][0] = Addr(c.g[A0][0] as u32).off(0x8).lw(c);
            c.g[V1][0] = sx(((c.g[V0][0] as u32) as i32 >> 16) as u32);
            let hi = c.g[V1][0];
            c.g[V0][0] |= hi;
            let v = c.g[V0][0];
            Addr(c.g[A0][0] as u32).off(0x8).sw(c, v);
            c.g[V1][0] = Addr(c.g[A2][0] as u32).off(0x18).lw(c);
            c.g[V0][0] = Addr(c.g[V1][0] as u32).off(0x8).lw(c);
            c.g[V0][0] |= 0x2;
            let v = c.g[V0][0];
            Addr(c.g[V1][0] as u32).off(0x8).sw(c, v);
            if c.g[A2][0] == 0 {
                c.cycles += 1;
                frame.restore_ra(c, 0);
            } else {
                c.cycles += 8;
                c.g[V0][0] = Addr(c.g[A2][0] as u32).off(0xc).lw(c);
                c.g[A1][0] = 0x3;
                c.g[A0][0] = Addr(c.g[V0][0] as u32).off(0x8).lh(c);
                c.g[V1][0] = Addr(c.g[V0][0] as u32).off(0xc).lw(c);
                let target = c.g[V1][0] as u32;
                c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                call_ptr(c, target, 0x0035_27f0)?;
                frame.restore_ra(c, 0);
            }
        } else {
            c.cycles += 2;
            c.g[A0][0] = c.g[A2][0];
            WORLD_OBJ_REPLACE_DEAD_CALLEE.call(c, 0x0035_2800)?;
            c.cycles += 1;
            frame.restore_ra(c, 0);
        }
        c.cycles += 2;
        frame.close(c);
        Ok(())
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::events::check_events;

    use crate::difftest::events::schedule;

    use crate::difftest::fakes::covered;

    use crate::difftest::fakes::machine;

    use crate::difftest::fakes::FAKE;

    use crate::difftest::scramble;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    /// Fixture layout (all inside DATA..DATA+0x4000, away from the fakes' log).
    pub(crate) const MA_SELF: u32 = DATA;

    pub(crate) const MA_NODE: u32 = DATA + 0x800;

    pub(crate) const MA_SKEL: u32 = DATA + 0x900;

    pub(crate) const MA_BONES: u32 = DATA + 0xa00;

    pub(crate) const MA_BIND: u32 = DATA + 0xc00;

    pub(crate) const MA_DEF: u32 = DATA + 0x1000;

    pub(crate) const MA_SRC: u32 = DATA + 0x1100;

    pub(crate) const MA_OWNER: u32 = DATA + 0x1200;

    pub(crate) const MA_OWNER_VT: u32 = DATA + 0x1300;

    pub(crate) const MA_MODEL_OWNER: u32 = DATA + 0x1400;

    pub(crate) const MA_MODEL_OWNER_VT: u32 = DATA + 0x1500;

    pub(crate) const MA_WORLD: u32 = DATA + 0x2000;

    pub(crate) const MA_RAND_CFG: u32 = DATA + 0x2100;

    pub(crate) const MA_INST: u32 = DATA + 0x3000;

    pub(crate) const MA_INST_HDR: u32 = DATA + 0x3100;

    pub(crate) const MA_TABLE: u32 = DATA + 0x3200;

    pub(crate) const MA_ENTRIES: u32 = DATA + 0x3300;

    pub(crate) const MA_SLOTS: u32 = DATA + 0x3500;

    pub(crate) const MA_MODELS: u32 = DATA + 0x3800;

    /// A real leaf returning 0 (for the "has bone matrices" slot).
    pub(crate) const MA_RETURNS_ZERO: u32 = 0x0014_06c0;

    /// An owner vtable: slots 8 (notify), 0xc0 (root), 0xd0 (has matrices),
    /// 0xd8 (matrices) with random deltas and fake methods; `no_mats` makes
    /// the "has matrices" slot return 0.
    pub(crate) fn mesh_anim_ctor_2_owner(
        c: &mut Cpu,
        r: &mut Rng,
        obj: u32,
        vt: u32,
        no_mats: bool,
    ) {
        c.bus.write32(obj + 0xc, vt);
        for (i, off) in [0x8u32, 0xc0, 0xd0, 0xd8].into_iter().enumerate() {
            let delta = (r.next_u32() as i16 as i32 & !3) as u32;
            c.bus.write16(vt + off, delta as u16);
            c.bus.write32(vt + off + 4, FAKE + 0x10 * i as u32);
        }
        if no_mats {
            c.bus.write32(vt + 0xd4, MA_RETURNS_ZERO);
        }
    }

    /// Memory for one seed: the object, its model node (focus flag set so
    /// WorldObj_ctor takes its short path), a skeleton of 0-5 bones, the
    /// def (model handle -1 or resolving to an instance with or without an
    /// owner), source and owner (each sometimes null), the world and the
    /// handle tables. Returns (owner, src).
    pub(crate) fn mesh_anim_ctor_2_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) -> (u32, u32) {
        let w = |c: &mut Cpu, a: u32, v: u32| c.bus.write32(a, v);
        for i in 0..0x1b0 {
            w(c, MA_SELF + 4 * i, r.next_u32());
        }
        // Model node.
        w(
            c,
            MA_NODE + MESH_ANIM_NODE_FLAGS,
            0x100 | (r.next_u32() & !0x100),
        );
        for i in 0..16 {
            let v = r.f32(3.0);
            w(c, MA_NODE + MESH_ANIM_NODE_ROOT + 4 * i, v);
        }
        w(c, MA_NODE + MESH_ANIM_NODE_SKEL, MA_SKEL);
        let scale = r.f32(2.0);
        w(c, MA_NODE + MESH_ANIM_NODE_SCALE, scale);
        // Skeleton: parents are -1 or an earlier bone.
        let count = seed % 6;
        w(c, MA_SKEL + MESH_ANIM_SKEL_COUNT, count);
        w(c, MA_SKEL + MESH_ANIM_SKEL_BONES, MA_BONES);
        for i in 0..5u32 {
            let parent = if i == 0 || r.next_u32() % 3 == 0 {
                u32::MAX
            } else {
                r.next_u32() % i
            };
            w(c, MA_BONES + 0x10 * i, parent);
            w(
                c,
                MA_BONES + 0x10 * i + MESH_ANIM_BONE_MTX,
                MA_BIND + 0x40 * i,
            );
            for k in 0..16 {
                let v = r.f32(2.0);
                w(c, MA_BIND + 0x40 * i + 4 * k, v);
            }
        }
        // Def.
        for i in 0..0xd {
            let v = r.f32(100.0);
            w(c, MA_DEF + 4 * i, v);
        }
        let handle = match seed % 3 {
            0 => u32::MAX,
            _ => (r.next_u32() % 4) << 8 | r.next_u32() % 4,
        };
        w(c, MA_DEF + MESH_ANIM_DEF_MODEL, handle);
        let bone = if (seed / 3) % 2 == 0 {
            u32::MAX
        } else {
            r.next_u32() % 24
        };
        w(c, MA_DEF + MESH_ANIM_DEF_BONE, bone);
        // Source.
        let src = if seed % 4 == 0 { 0 } else { MA_SRC };
        for i in 0..0x10 {
            let v = r.f32(10.0);
            w(c, MA_SRC + 4 * i, v);
        }
        // Owner (the constructing object).
        let owner = if (seed / 2) % 3 == 0 { 0 } else { MA_OWNER };
        mesh_anim_ctor_2_owner(c, r, MA_OWNER, MA_OWNER_VT, seed % 5 == 0);
        mesh_anim_ctor_2_owner(c, r, MA_MODEL_OWNER, MA_MODEL_OWNER_VT, seed % 7 == 0);
        // World: seconds per tick, degrees-to-radians literal, the random
        // node config of MeshAnim_RandomizeNodes.
        w(c, GAME_GP - 0x848, MA_WORLD);
        w(c, MA_WORLD + 0x14, (1.0f32 / 60.0).to_bits());
        w(c, GAME_GP - 0x2a8c, 0.017_453_292f32.to_bits());
        w(c, GAME_GP + 0x2a74, MA_RAND_CFG);
        w(c, MA_RAND_CFG + 0x10, 1 + r.next_u32() % 50);
        let v = r.f32(4.0);
        w(c, MA_RAND_CFG + 0x14, v);
        // World instance -> header -> entry table -> slot tables -> models.
        w(c, GAME_GP + 0x16c8, MA_INST);
        w(c, MA_INST, MA_INST_HDR);
        w(c, MA_INST_HDR + 8, MA_TABLE);
        for i in 0..4u32 {
            let entry = MA_ENTRIES + 0x40 * i;
            w(
                c,
                MA_TABLE + 4 * i,
                if r.next_u32() % 5 == 0 { 0 } else { entry },
            );
            w(c, entry + 0x1c, MA_SLOTS + 0x40 * i);
            for j in 0..4u32 {
                let model = MA_MODELS + 0x20 * (4 * i + j);
                let word = match r.next_u32() % 5 {
                    0 => r.next_u32() & 0xff,
                    _ => (model >> 2) << 8 | (r.next_u32() & 0xff),
                };
                w(c, MA_SLOTS + 0x40 * i + 4 * j, word);
                let mo = if r.next_u32() % 3 == 0 {
                    0
                } else {
                    MA_MODEL_OWNER
                };
                w(c, model + 0xc, mo);
            }
        }
        (owner, src)
    }

    /// Argument registers: self, list 0, model node, def, source, owner.
    pub(crate) fn mesh_anim_ctor_2_args(c: &mut Cpu, owner: u32, src: u32) {
        c.pc = 0x0035_1b40;
        c.g[A0][0] = sx(MA_SELF);
        c.g[A1][0] = 0;
        c.g[A2][0] = sx(MA_NODE);
        c.g[A3][0] = sx(MA_DEF);
        c.g[T0][0] = sx(src);
        c.g[T1][0] = sx(owner);
    }

    /// MeshAnim_ctor_2: owner bone matrices or local ones from the
    /// skeleton, def model handle (none / missing entry / dead slot /
    /// instance with or without owner), def bone index, source and owner
    /// present or null; fake owner methods unwind at random calls.
    #[test]
    fn mesh_anim_ctor_2_matches() {
        covered(
            ee::s11::f_00351b40__generated,
            mesh_anim_ctor_2,
            240,
            &|c, seed| {
                let mut r = machine(c, seed, 0x35_1b40, 4);
                let (owner, src) = mesh_anim_ctor_2_fixture(c, &mut r, seed);
                mesh_anim_ctor_2_args(c, owner, src);
            },
        );
    }

    /// The same with events due inside the loops (array countdowns, the
    /// local bone matrices, the bind-pose split).
    #[test]
    fn mesh_anim_ctor_2_events_match() {
        check_events(
            ee::s11::f_00351b40__generated,
            mesh_anim_ctor_2,
            120,
            &|c, seed| {
                let mut r = machine(c, seed, 0x35_1b41, 0);
                let (owner, src) = mesh_anim_ctor_2_fixture(c, &mut r, seed);
                let mode = schedule(c, &mut r, seed, 0x0035_1b40);
                // Spread the first due event over the whole body (identically
                // for both runs).
                let k = 40 + (r.next_u32() % 900) as u64;
                if mode != crate::difftest::events::Events::Off {
                    c.next_event = c.cycles + k;
                }
                mesh_anim_ctor_2_args(c, owner, src);
                mode
            },
        );
    }

    pub(crate) use crate::game::lib::snd::tests::{MeshAnimFakeSlots, FAKE_CTRL, FAKE_MAGIC};

    #[test]
    fn mesh_anim_randomize_nodes_matches() {
        use crate::difftest::fakes::machine;
        use crate::difftest::{check, DATA, GAME_GP};
        let _slots = MeshAnimFakeSlots::install();
        check(
            ssx3_ee::s11::f_00352230__generated,
            mesh_anim_randomize_nodes,
            120,
            &|c, seed| {
                let mut r = machine(c, seed, 0x0035_2230, 5);
                // This machine's call to the faked RNG (see snd.rs).
                c.bus.write32(FAKE_CTRL, FAKE_MAGIC);
                let (this, model, nodes, rate) =
                    (DATA + 0x1000, DATA + 0x2000, DATA + 0x3000, DATA + 0x4000);
                // No nodes at all on some seeds (negative and zero counts).
                let count = match seed % 6 {
                    0 => 0i32,
                    1 => -1,
                    n => 1 + (n as i32 % 3),
                };
                c.bus.write32(this + MESH_MODEL, model);
                c.bus.write32(model + MESH_NODE_LIST, nodes);
                c.bus.write32(nodes + MESH_NODE_COUNT, count as u32);
                c.bus.write32(this + MESH_SPIN_SCALE, r.f32(4.0));
                for k in 0..3u32 {
                    c.bus.write32(this + MESH_VMAX + 4 * k, r.f32(20.0));
                }
                for k in 0..4u32 {
                    c.bus.write32(this + MESH_VBASE + 4 * k, r.f32(2.0));
                }
                // The frame-rate struct: divisor and velocity scale.
                c.bus.write32(GAME_GP + MESH_FRAME_RATE_GP, rate);
                c.bus.write32(
                    rate + 0x10,
                    match seed % 4 {
                        0 => 30u32,
                        1 => 60,
                        2 => 120,
                        _ => 1 + r.next_u32() % 200,
                    },
                );
                c.bus.write32(rate + 0x14, r.f32(2.0));
                c.g[A0][0] = this as u64;
            },
        );
    }

    /// `IntersectInfo_Clear` zeroes the two blocks and the word between them
    /// (the real `MEM_fill`).
    #[test]
    fn intersect_info_clear_matches() {
        use crate::difftest::fakes::machine;
        use crate::difftest::{check, fill, DATA};
        check(
            ee::s11::f_003513d0__generated,
            intersect_info_clear,
            100,
            &|c, seed| {
                let mut r = machine(c, seed, 0x35_13d0, 0);
                c.pc = 0x0035_13d0;
                let info = DATA + 0x100;
                fill(c, &mut r, info, 0x30);
                c.g[A0][0] = sx(info);
            },
        );
    }

    use crate::difftest::fill;

    /// A `WorldObj` at `obj` with an instance at `inst` (random flags,
    /// pointing back or not) and process-list neighbours or not, as
    /// `world_obj_dtor_matches` builds it. Flags in `a1` without the delete
    /// bit, so nothing is freed.
    pub(crate) fn oc339_world_obj(c: &mut Cpu, r: &mut Rng, seed: u32, obj: u32) {
        let inst = obj + 0x100;
        fill(c, r, obj, 8);
        c.bus.write16(obj + 0x10, (r.next_u32() % 8) as u16);
        if seed % 3 == 0 {
            c.bus.write32(obj + 4, 0);
        } else {
            c.bus.write32(obj + 4, obj + 0x200);
            c.bus
                .write32(obj + 8, if seed % 3 == 1 { 0 } else { obj + 0x300 });
        }
        c.bus
            .write32(obj + 0x18, if seed % 7 == 0 { 0 } else { inst });
        c.bus.write32(inst + 0x8, r.next_u32());
        c.bus
            .write32(inst + 0xc, if seed % 2 == 0 { obj } else { r.next_u32() });
        c.g[A0][0] = obj as u64;
        c.g[A1][0] = (r.next_u32() & !1) as u64;
    }

    /// `MeshAnim_v01`: the `world_obj_dtor_matches` fixture; the real
    /// `WorldObj` destructor runs.
    #[test]
    fn mesh_anim_v01_matches() {
        check(
            ee::s11::f_00352208__generated,
            mesh_anim_v01,
            300,
            &|c, seed| {
                let mut r = Rng(0x35_2208 ^ (seed as u64) << 8);
                scramble(c, &mut r);
                c.pc = 0x0035_2208;
                c.g[GP][0] = GAME_GP as u64;
                oc339_world_obj(c, &mut r, seed, DATA);
            },
        );
    }

    pub(crate) use crate::game::main::ssxapp::tests::oc429_machine;

    pub(crate) use crate::game::main::ssxapp::tests::OC429_FX;

    /// `InstancesMan_CopyInstance` (the 0xa0-byte copy runs for real).
    #[test]
    fn instances_man_copy_instance_matches() {
        check(
            ee::s11::f_00351270__generated,
            instances_man_copy_instance,
            40,
            &|c, seed| {
                let mut r = oc429_machine(c, seed, 0x351270, 0, 0x0035_1270);
                let dst = OC429_FX + 0x400;
                let src = OC429_FX + 0x800;
                fill(c, &mut r, dst, 0x28);
                fill(c, &mut r, src, 0x28);
                c.g[A0][0] = r.next_u32() as u64;
                c.g[A1][0] = dst as u64;
                c.g[A2][0] = src as u64;
            },
        );
    }

    use crate::difftest::fakes::fall_back;
    use crate::difftest::fakes::hook;
    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    /// Gate word of the no-op callee fakes (test RAM, away from the fixtures).
    pub(crate) const GATE: u32 = DATA + 0x20_0000;

    pub(crate) const GATE_ON: u32 = 0x0587_0587;

    pub(crate) const SEEDS: u32 = 64;

    pub(crate) fn gate_on(c: &mut Cpu) {
        c.bus.write32(GATE, GATE_ON);
    }

    /// A callee that returns at once with the registers as they are while
    /// the gate is on; otherwise the body it replaced.
    macro_rules! noop_fake {
        ($fake:ident, $prev:ident, $gen:path) => {
            static $prev: AtomicUsize = AtomicUsize::new(0);
            fn $fake(c: &mut Cpu) {
                if c.bus.read32(GATE) != GATE_ON {
                    return fall_back(c, &$prev, $gen);
                }
                crate::abi::ret(c);
            }
        };
    }

    noop_fake!(
        oc587_fake_world_obj_save,
        OC587_PREV_WORLD_OBJ_SAVE,
        ee::s11::f_0034fe90__generated
    );

    noop_fake!(
        oc587_fake_game_process_dtor,
        OC587_PREV_GAME_PROCESS_DTOR,
        ee::s11::f_003546c8__generated
    );

    noop_fake!(
        oc587_fake_evaluate,
        OC587_PREV_EVALUATE,
        ee::s11::f_00351538__generated
    );

    noop_fake!(
        oc587_fake_clear,
        OC587_PREV_CLEAR,
        ee::s11::f_003513d0__generated
    );

    noop_fake!(
        oc587_fake_set_source,
        OC587_PREV_SET_SOURCE,
        ee::s11::f_00351398__generated
    );

    noop_fake!(
        oc587_fake_evaluate_matrix,
        OC587_PREV_EVALUATE_MATRIX,
        ee::s11::f_00351800__generated
    );

    noop_fake!(
        oc587_fake_world_obj_ctor_2,
        OC587_PREV_WORLD_OBJ_CTOR_2,
        ee::s11::f_0034fb90__generated
    );

    noop_fake!(
        oc587_fake_replace_dead,
        OC587_PREV_REPLACE_DEAD,
        ee::s11::f_0034fe28__generated
    );

    noop_fake!(
        oc587_fake_run_update_hook,
        OC587_PREV_RUN_UPDATE_HOOK,
        ee::s09::f_002d1a30__generated
    );

    /// Hook the gated fakes (once per process).
    pub(crate) fn install_fakes() {
        hook(
            addr_of_mut!(ee::s11::OVERRIDE_0034FE90),
            oc587_fake_world_obj_save,
            &OC587_PREV_WORLD_OBJ_SAVE,
        );
        hook(
            addr_of_mut!(ee::s11::OVERRIDE_003546C8),
            oc587_fake_game_process_dtor,
            &OC587_PREV_GAME_PROCESS_DTOR,
        );
        hook(
            addr_of_mut!(ee::s11::OVERRIDE_00351538),
            oc587_fake_evaluate,
            &OC587_PREV_EVALUATE,
        );
        hook(
            addr_of_mut!(ee::s11::OVERRIDE_003513D0),
            oc587_fake_clear,
            &OC587_PREV_CLEAR,
        );
        hook(
            addr_of_mut!(ee::s11::OVERRIDE_00351398),
            oc587_fake_set_source,
            &OC587_PREV_SET_SOURCE,
        );
        hook(
            addr_of_mut!(ee::s11::OVERRIDE_00351800),
            oc587_fake_evaluate_matrix,
            &OC587_PREV_EVALUATE_MATRIX,
        );
        hook(
            addr_of_mut!(ee::s11::OVERRIDE_0034FB90),
            oc587_fake_world_obj_ctor_2,
            &OC587_PREV_WORLD_OBJ_CTOR_2,
        );
        hook(
            addr_of_mut!(ee::s11::OVERRIDE_0034FE28),
            oc587_fake_replace_dead,
            &OC587_PREV_REPLACE_DEAD,
        );
        hook(
            addr_of_mut!(ee::s09::OVERRIDE_002D1A30),
            oc587_fake_run_update_hook,
            &OC587_PREV_RUN_UPDATE_HOOK,
        );
    }

    /// A table-call leaf: returns v0 = 0 with no other effect (0x1406c0).
    pub(crate) const LEAF: u32 = 0x0014_06c0;

    #[test]
    fn intersect_info_evaluate_channels_matches() {
        install_fakes();
        check(
            ee::s11::f_00351a60__generated,
            intersect_info_evaluate_channels,
            SEEDS,
            &|c, seed| {
                let mut r = Rng(0x587_1a60 ^ seed as u64);
                scramble(c, &mut r);
                gate_on(c);
                c.pc = 0x0035_1a60;
                c.g[A0][0] = sx(DATA + 0x400 + (seed % 2) * 0x100);
            },
        );
    }

    /// The channel-table fixture shared by the save and load twins: `o`
    /// points at a record whose `+off` halfword and `+off+4` hook pointer
    /// the function reads.
    pub(crate) fn channel_fixture(c: &mut Cpu, seed: u32, off: u32) {
        c.bus.write32(DATA + 0x100, DATA + 0x200);
        c.bus
            .write16(DATA + 0x200 + off, ((seed % 4) * 0x10) as u16);
        c.bus.write32(DATA + 0x200 + off + 4, LEAF);
    }

    #[test]
    fn intersect_info_save_channels_matches() {
        check(
            ee::s11::f_00351410__generated,
            intersect_info_save_channels,
            SEEDS,
            &|c, seed| {
                let mut r = Rng(0x587_1410 ^ seed as u64);
                scramble(c, &mut r);
                c.pc = 0x0035_1410;
                c.g[A0][0] = sx(DATA + 0x300);
                c.g[A1][0] = sx(DATA + 0x100);
                channel_fixture(c, seed, 0x8);
            },
        );
    }

    #[test]
    fn intersect_info_load_channels_matches() {
        check(
            ee::s11::f_00351448__generated,
            intersect_info_load_channels,
            SEEDS,
            &|c, seed| {
                let mut r = Rng(0x587_1448 ^ seed as u64);
                scramble(c, &mut r);
                c.pc = 0x0035_1448;
                c.g[A0][0] = sx(DATA + 0x300);
                c.g[A1][0] = sx(DATA + 0x100);
                channel_fixture(c, seed, 0x10);
            },
        );
    }

    #[test]
    fn intersect_info_ctor_matches() {
        install_fakes();
        check(
            ee::s11::f_00351330__generated,
            intersect_info_ctor,
            SEEDS,
            &|c, seed| {
                let mut r = Rng(0x587_1330 ^ seed as u64);
                scramble(c, &mut r);
                gate_on(c);
                c.pc = 0x0035_1330;
                c.g[A0][0] = sx(DATA + 0x400);
                c.g[A1][0] = sx(DATA + 0x800 + (seed % 2) * 0x40);
                c.f[12] = r.next_u32();
            },
        );
    }

    #[test]
    fn intersect_info_ctor_2_matches() {
        install_fakes();
        check(
            ee::s11::f_00351480__generated,
            intersect_info_ctor_2,
            SEEDS,
            &|c, seed| {
                let mut r = Rng(0x587_1480 ^ seed as u64);
                scramble(c, &mut r);
                gate_on(c);
                c.pc = 0x0035_1480;
                c.g[A0][0] = sx(DATA + 0x400);
                c.g[A1][0] = sx(DATA + 0x800 + (seed % 2) * 0x40);
                c.f[12] = r.next_u32();
                for i in 0..16 {
                    c.bus.write32(0x004f_f1a0 + i * 4, r.next_u32());
                }
            },
        );
    }

    #[test]
    fn intersect_info_ctor_3_matches() {
        install_fakes();
        check(
            ee::s11::f_00351a10__generated,
            intersect_info_ctor_3,
            SEEDS,
            &|c, seed| {
                let mut r = Rng(0x587_1a10 ^ seed as u64);
                scramble(c, &mut r);
                gate_on(c);
                c.pc = 0x0035_1a10;
                c.g[A0][0] = sx(DATA + 0x400 + (seed % 2) * 0x100);
                c.f[12] = r.next_u32();
            },
        );
    }

    #[test]
    fn mesh_anim_ctor_matches() {
        install_fakes();
        check(
            ee::s11::f_00352168__generated,
            mesh_anim_ctor,
            SEEDS,
            &|c, seed| {
                let mut r = Rng(0x587_2168 ^ seed as u64);
                scramble(c, &mut r);
                gate_on(c);
                c.pc = 0x0035_2168;
                c.g[A0][0] = sx(DATA + 0x100);
                c.g[A2][0] = sx(DATA + 0x500);
                c.bus.write32(DATA + 0x500, DATA + 0x600);
                c.bus.write16(DATA + 0x610, ((seed % 4) * 0x10) as u16);
                c.bus.write32(DATA + 0x614, LEAF);
            },
        );
    }

    #[test]
    fn mesh_anim_kill_matches() {
        install_fakes();
        check(
            ee::s11::f_00352780__generated,
            mesh_anim_kill_2,
            SEEDS,
            &|c, seed| {
                let mut r = Rng(0x587_2780 ^ seed as u64);
                scramble(c, &mut r);
                gate_on(c);
                c.pc = 0x0035_2780;
                // mode 0: node already dead (replace), 1: live node with a hook,
                // 2: a null self (the store path with the null test taken)
                let mode = seed % 3;
                let this = if mode == 2 { 0 } else { DATA + 0x400 };
                c.g[A0][0] = sx(this);
                if mode == 2 {
                    c.bus.write32(0x6b0, 1);
                } else {
                    c.bus
                        .write32(DATA + 0x400 + 0x6b0, if mode == 0 { 0 } else { 1 });
                    c.bus.write32(DATA + 0x400 + 0x18, DATA + 0x800);
                    c.bus.write32(DATA + 0x400 + 0xc, DATA + 0x900);
                    c.bus.write32(DATA + 0x800 + 0x8, r.next_u32());
                    c.bus.write32(DATA + 0x800, 0x1234_5678);
                    c.bus.write16(DATA + 0x908, 0x20);
                    c.bus.write32(DATA + 0x90c, LEAF);
                }
            },
        );
    }
}
