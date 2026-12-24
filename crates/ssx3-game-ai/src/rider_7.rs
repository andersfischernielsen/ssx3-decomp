//! `src/ai/ai.cpp`, native (cluster n7, list `list-n7-ai-rider-7`): `Rider_UpdateSkeleton`
//! (`cRider_updateSkeleton`).
//!
//! The rider, its model (bone tables) and the bones stay in guest RAM at their layout, through
//! the named offsets below. The transform the pose is built from (position and rotation), the
//! four-quadword pose handed to `RiderModel_ApplyPose`, the leg target handed to
//! `Rider_SolveLegIK` and the sine/cosine outputs live in a scratch frame below `sp` of the size
//! the old body's frame gave them (`0x1b0`), because register-level callees fill or read them.
//! Every other temporary of the old body (the stack round trips of the VU0 code) is a Rust value.
//!
//! Floats: the VU0 macro code (vector scale, add, subtract, cross product, the four-lane dot
//! product, `sqrt` and `div` into Q, the quaternion product and rotation, the rotation rows of
//! a quaternion) goes through [`VuF32`] lane by lane in the old instruction order; the FPU code
//! (the bone axis from its quaternion, the spine angle, the scaled pelvis offset) and the compares
//! go through [`FpuF32`].
//!
//! Not reproduced on purpose: cycle charges, event delivery in the compiler's empty two-pass
//! loop, the old frame's callee-saved register saves, VU0 register/accumulator/Q leftovers, FCC
//! and FPR leftovers and scratch values left in registers. Kernel services: none.

use crate::abi::arg;
use crate::call::{gcall, Unwound};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;
use ssx3_game_animation::animmodel::{
    local_pose_entry, set_local_pose_entry, set_skel_bone, skel_bone, BoneRecord, MODEL_BONES,
};

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w), as stored in a quadword.
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

/// `int Rider_GetSubState(Rider*)`.
const GET_SUB_STATE: u32 = 0x0011_fee8;
/// `void RiderSpinSub_ApplyPoseRotation(SpinSub*, Xform* root)`.
const SPIN_SUB_APPLY_POSE_ROTATION: u32 = 0x0013_4dd0;
/// `void Rider_UpdateBoardLean(Rider*, Xform* root)`.
const UPDATE_BOARD_LEAN: u32 = 0x0011_fa10;
/// `void RiderModel_ApplyPose(RiderModel*, Pose*)`.
const MODEL_APPLY_POSE: u32 = 0x0031_0200;
/// `float Math_Asin(float)` (`f12` in, `f0` out).
const MATH_ASIN: u32 = 0x0031_c128;
/// `void Math_SinCos(float angle /*f12*/, float* sin, float* cos)`.
const MATH_SIN_COS: u32 = 0x0031_be50;
/// `void Rider_SolveLegIK(Rider*, LegDesc*, Xform* target)`, the weight in `f12`.
const SOLVE_LEG_IK: u32 = 0x0011_f3d8;
/// `void Rider_UpdateSphereTree(Rider*)`.
const UPDATE_SPHERE_TREE: u32 = 0x0010_6828;

// --- Guest data and struct offsets. ------------------------------------------------------------

/// The rider's position (`+0x110`) and rotation quaternion (`+0x120`), the root transform.
const R_POS: u32 = 0x110;
const R_ROT: u32 = 0x120;
/// The root transform used when the bones are reset (`+0x130` position, `+0x140` rotation).
const R_ROOT_POS: u32 = 0x130;
const R_ROOT_ROT: u32 = 0x140;
/// Non-zero: reset the root bones this frame.
const R_RESET_ROOT: u32 = 0x150;
/// The world matrix (three rows, then the position at `+0x30`).
const R_WORLD_MATRIX: u32 = 0x160;
/// The spin input (`+0x2c8`), the spine twist amount (`+0x2bc`), the leg weight (`+0x318`) and
/// the spine tilt amount (`+0x31c`).
const R_SPIN: u32 = 0x2c8;
const R_TWIST: u32 = 0x2bc;
const R_LEG_WEIGHT: u32 = 0x318;
const R_TILT: u32 = 0x31c;
/// The ground up vector (`+0x370`) and the vector the spine turns towards (`+0x390`).
const R_UP: u32 = 0x370;
const R_TWIST_TARGET: u32 = 0x390;
/// The spin sub-state object (`+0x77c`; its `+0x230` is the pose rotation part).
const R_SPIN_SUB: u32 = 0x77c;
const SPIN_SUB_POSE: u32 = 0x230;
/// The rider's model (`+0x780`).
const R_MODEL: u32 = 0x780;
/// The model's bone offsets (`+0x24`, 16 bytes a bone), bone rotations (`+0x28`, 16 bytes a bone),
/// bones (`+0x2c`, 32 bytes a bone: position, then rotation at `+0x10`) and scale (`+0x140`).
const M_BONE_OFFSETS: u32 = 0x24;
const M_BONE_ROTATIONS: u32 = 0x28;
#[cfg(all(test, feature = "ee-reference"))]
const M_BONES: u32 = 0x2c;
const M_SCALE: u32 = 0x140;
/// The bone indices: the spine (`+0x8a0`) and the pelvis (`+0x8a4`).
const R_SPINE_BONE: u32 = 0x8a0;
const R_PELVIS_BONE: u32 = 0x8a4;
/// The leg descriptors (`+0x8e0`, `+0x910`): the hip offset at `+0x10`, the rotation at `+0x20`.
const R_LEG_A: u32 = 0x8e0;
const R_LEG_B: u32 = 0x910;
const LEG_OFFSET: u32 = 0x10;
const LEG_ROTATION: u32 = 0x20;
/// A bone's rotation quaternion (`+0x10`).
#[cfg(all(test, feature = "ee-reference"))]
const BONE_ROT: u32 = 0x10;
/// The sub-state in which the board spins (5) and the one without leg and spin work (13).
const SUB_STATE_SPIN: u32 = 5;
const SUB_STATE_NO_LEGS: u32 = 0xd;

/// The pivot (`0x4ff130`), the Y axis (`0x4ff160`) and the identity quaternion (`0x4ff220`).
const PIVOT: u32 = 0x004f_f130;
const AXIS_Y: u32 = 0x004f_f160;
const IDENTITY_QUAT: u32 = 0x004f_f220;

/// `.lit4` words (`gp`-relative): the shortest spine-twist axis length that counts, and the
/// angle offsets (about -pi/2 and +pi/2) of the mirrored and plain case.
const LIT_MIN_LEN: u32 = 0x7984;
const LIT_ANGLE_BEHIND: u32 = 0x7980;
const LIT_ANGLE_AHEAD: u32 = 0x797c;
/// 0.5.
const HALF: FpuF32 = FpuF32(0x3f00_0000);

/// The scratch frame (the old frame's locals reached `0x1b0`): the root transform (`sp+0`
/// position, `sp+0x10` rotation), the pose (`sp+0x20`: position, rotation, position, rotation),
/// the leg target (`sp+0x60`; the old body also left copies at `+0x80..+0xaf`) and the sine and
/// cosine outputs of the two spine cases.
const FRAME: u32 = 0x1b0;
const FR_POS: u32 = 0x00;
const FR_ROT: u32 = 0x10;
const FR_POSE: u32 = 0x20;
const FR_LEG: u32 = 0x60;
const FR_SIN_COS_BEHIND: u32 = 0x130;
const FR_SIN_COS_AHEAD: u32 = 0x138;

const UPDATE_SKELETON: u32 = 0x0011_eb98;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

/// A `.lit4` constant at `gp - off`.
fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    let gp = c.g[GP][0] as u32;
    rdf(c, gp.wrapping_sub(off))
}

fn vu(f: FpuF32) -> VuF32 {
    VuF32(f.0)
}

/// A quadword (`lq`/`lqc2`: the low four address bits are ignored).
fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

/// Bone `index`'s entry of the model's local pose array at `table` (`M_BONE_OFFSETS` /
/// `M_BONE_ROTATIONS`); a pointer in no live block or a bone past the block halts.
fn pose_q(c: &mut Cpu, model: u32, table: u32, index: u32) -> V4 {
    match local_pose_entry(c, model, table, index) {
        Some(e) => e.map(VuF32),
        None => {
            (c.hooks.fatal)(
                c,
                UPDATE_SKELETON,
                "Rider_UpdateSkeleton: local pose array missing or bone past its block",
            );
            [VuF32::ZERO; 4]
        }
    }
}

/// Bone `index`'s record of the model's typed skeleton; a pointer in no live block or a bone past
/// the block halts.
fn bone_rec(c: &mut Cpu, model: u32, index: u32) -> BoneRecord {
    match skel_bone(c, model, index) {
        Some(e) => e,
        None => {
            (c.hooks.fatal)(
                c,
                UPDATE_SKELETON,
                "Rider_UpdateSkeleton: skeleton array missing or bone past its block",
            );
            [0; 8]
        }
    }
}

fn set_bone_rec(c: &mut Cpu, model: u32, index: u32, rec: BoneRecord) {
    if !set_skel_bone(c, model, index, rec) {
        (c.hooks.fatal)(
            c,
            UPDATE_SKELETON,
            "Rider_UpdateSkeleton: skeleton array missing or bone past its block",
        );
    }
}

/// The position (words 0..4) of a bone record.
fn rec_pos(r: &BoneRecord) -> V4 {
    [VuF32(r[0]), VuF32(r[1]), VuF32(r[2]), VuF32(r[3])]
}

/// The rotation quaternion (words 4..8) of a bone record.
fn rec_rot(r: &BoneRecord) -> V4 {
    [VuF32(r[4]), VuF32(r[5]), VuF32(r[6]), VuF32(r[7])]
}

/// Write the typed skeleton back to the guest bytes (the next call is a register-level callee
/// that reads or writes the bones); the next typed access loads them again.
fn release_bones(c: &mut Cpu, model: u32) {
    let array = rd32(c, model.wrapping_add(MODEL_BONES));
    c.release_object(array);
}

fn set_pose_q(c: &mut Cpu, model: u32, table: u32, index: u32, v: V4) {
    if !set_local_pose_entry(c, model, table, index, v.map(|l| l.0)) {
        (c.hooks.fatal)(
            c,
            UPDATE_SKELETON,
            "Rider_UpdateSkeleton: local pose array missing or bone past its block",
        );
    }
}

/// `vadd.xyzw` / `vsub.xyzw`.
fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

/// `vmulx.xyzw` / `vmulq`: every lane times a scalar.
fn vscale(a: V4, s: VuF32) -> V4 {
    [a[0] * s, a[1] * s, a[2] * s, a[3] * s]
}

/// The four-lane dot product the old body builds in `vf4.x`: `vmul`, then `adda.x` (lane x plus
/// lane y), `madda.x` and `madd.x` with `vf6.x = 1` (plus lane z, plus lane w).
fn vdot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// `opmula` then `opmsub` (`vf4 = a`, `vf5 = b`) and `w = w - w`: the cross product `a x b`.
fn vcross(a: V4, b: V4) -> V4 {
    let acc = [a[1] * b[2], a[2] * b[0], a[0] * b[1]];
    [
        VuF32::msub(acc[0], b[1], a[2]),
        VuF32::msub(acc[1], b[2], a[0]),
        VuF32::msub(acc[2], b[0], a[1]),
        VuF32::ZERO,
    ]
}

/// The quaternion product `a (x) b` the old body builds in `vf8`: the vector part is
/// `a.xyz * b.w + b.xyz * a.w + a.xyz x b.xyz` (accumulated in that order), `w` is
/// `a.w b.w - a.x b.x - a.y b.y - a.z b.z`.
fn qmul(a: V4, b: V4) -> V4 {
    let one = VuF32::ONE;
    let prod = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let cross = vcross(a, b);
    let mut out = [VuF32::ZERO; 4];
    for i in 0..3 {
        let acc = a[i] * b[3];
        let acc = VuF32::madd(acc, b[i], a[3]);
        out[i] = VuF32::madd(acc, cross[i], one);
    }
    let acc = prod[3] - prod[0];
    let acc = VuF32::msub(acc, one, prod[1]);
    out[3] = VuF32::msub(acc, one, prod[2]);
    out
}

/// The vector `v` rotated by the quaternion `q` (`v + 2 q.w (q x v) + 2 q x (q x v)`, through
/// two cross products and the accumulator), `w` = 0.
fn rotate_by_quat(q: V4, v: V4) -> V4 {
    let c6 = vcross(q, v);
    let c7 = vcross(q, c6);
    let one = VuF32::ONE;
    let mut out = [VuF32::ZERO; 4];
    for i in 0..3 {
        let mut acc = v[i] * one;
        acc = VuF32::madd(acc, c6[i], q[3]);
        acc = VuF32::madd(acc, c6[i], q[3]);
        acc = VuF32::madd(acc, c7[i], one);
        out[i] = VuF32::madd(acc, c7[i], one);
    }
    out
}

/// The first three rows of the rotation matrix of the quaternion `q` as the VU0 macro code builds
/// them (`vf5 = 2q`, `vf6 = 2q * q`, `vf7 = 2q * w`, `vf8 = (2yz, 2zx, 2xy)` and the accumulator
/// sums in their order; the `w` of every row is 0).
fn quat_rows(q: V4) -> [V4; 3] {
    let [x, y, z, w] = q;
    let (zero, one) = (VuF32::ZERO, VuF32::ONE);
    let (x2, y2, z2) = (x + x, y + y, z + z);
    let sq = [x2 * x, y2 * y, z2 * z];
    let sw = [x2 * w, y2 * w, z2 * w];
    let c8 = [
        VuF32::madd(y2 * z, zero, zero),
        VuF32::madd(z2 * x, zero, zero),
        VuF32::madd(x2 * y, zero, zero),
    ];
    let m00 = VuF32::msub(one - sq[1], one, sq[2]);
    let m11 = VuF32::msub(one - sq[2], one, sq[0]);
    let m22 = VuF32::msub(one - sq[0], one, sq[1]);
    let m01 = VuF32::madd(zero + c8[2], one, sw[2]);
    let m12 = VuF32::madd(zero + c8[0], one, sw[0]);
    let m21 = VuF32::msub(zero + c8[0], one, sw[0]);
    let m02 = VuF32::msub(zero + c8[1], one, sw[1]);
    let m10 = VuF32::msub(zero + c8[2], one, sw[2]);
    let m20 = VuF32::madd(zero + c8[1], one, sw[1]);
    [
        [m00, m01, m02, zero],
        [m10, m11, m12, zero],
        [m20, m21, m22, zero],
    ]
}

/// Run `f` with a scratch frame of `size` bytes below `sp` (the buffers a register-level callee
/// reads and fills); `sp` is put back.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

/// Finish a function that made calls: put the caller's return address back (nothing if a callee
/// unwound).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- Rider_UpdateSkeleton. ---------------------------------------------------------------------

/// `void Rider_UpdateSkeleton(Rider* r)` (0x11eb98, `cRider_updateSkeleton`): the per-frame pose.
/// The root transform (`+0x110` position, `+0x120` rotation) is copied to the frame, spun
/// (`RiderSpinSub_ApplyPoseRotation`, sub-state 5) and leaned (`Rider_UpdateBoardLean`); the pose
/// root is that transform, its position offset along the Y axis by the spin input (`+0x2c8`,
/// rotated by the root; not in sub-state 13); the root bones are reset when `+0x150` is set;
/// `RiderModel_ApplyPose`; then the spine twist (`+0x2bc`: the bone `+0x8a0` turned towards
/// `+0x390` about their cross product by `asin` of its length, mirrored when the dot product is
/// negative) and tilt (`+0x31c`: the bone's position moved along the up vector), the pelvis
/// (`+0x8a4`) re-hung from the spine, both legs solved (`+0x318`, not in sub-state 13), and the
/// world matrix (`+0x160`) built from the root transform before `Rider_UpdateSphereTree`.
pub fn rider_update_skeleton(c: &mut Cpu, r: u32) -> R<()> {
    framed(c, FRAME, |c, buf| update_skeleton(c, r, buf))
}

fn update_skeleton(c: &mut Cpu, r: u32, buf: u32) -> R<()> {
    // The root transform, spun and leaned by the register-level helpers through the frame.
    let rot = rdq(c, r.wrapping_add(R_ROT));
    let pos = rdq(c, r.wrapping_add(R_POS));
    wrq(c, buf + FR_ROT, rot);
    wrq(c, buf + FR_POS, pos);
    let sub = gcall(c, GET_SUB_STATE, [r])?;
    if sub == SUB_STATE_SPIN {
        let spin_sub = rd32(c, r.wrapping_add(R_SPIN_SUB));
        gcall(
            c,
            SPIN_SUB_APPLY_POSE_ROTATION,
            [spin_sub.wrapping_add(SPIN_SUB_POSE), buf],
        )?;
    }
    gcall(c, UPDATE_BOARD_LEAN, [r, buf])?;

    // The pose root: the transform twice (position, rotation, position, rotation), the first
    // position offset along the Y axis by the spin.
    let pos = rdq(c, buf + FR_POS);
    let rot = rdq(c, buf + FR_ROT);
    let mut pose_pos = pos;
    let sub = gcall(c, GET_SUB_STATE, [r])?;
    if sub != SUB_STATE_NO_LEGS {
        let spin = rdf(c, r.wrapping_add(R_SPIN));
        if !spin.eq_s(FpuF32::ZERO) {
            let axis = rdq(c, AXIS_Y);
            let scaled = vscale(axis, vu(spin));
            let offset = rotate_by_quat(rot, scaled);
            pose_pos = vadd(pos, offset);
        }
    }
    wrq(c, buf + FR_POSE, pose_pos);
    wrq(c, buf + FR_POSE + 0x10, rot);
    wrq(c, buf + FR_POSE + 0x20, pos);
    wrq(c, buf + FR_POSE + 0x30, rot);
    if rd32(c, r.wrapping_add(R_RESET_ROOT)) != 0 {
        reset_root_bones(c, r);
        let root_pos = rdq(c, r.wrapping_add(R_ROOT_POS));
        let root_rot = rdq(c, r.wrapping_add(R_ROOT_ROT));
        wrq(c, buf + FR_POSE + 0x20, root_pos);
        wrq(c, buf + FR_POSE + 0x30, root_rot);
    }

    // Forward kinematics.
    let model = rd32(c, r.wrapping_add(R_MODEL));
    release_bones(c, model);
    gcall(c, MODEL_APPLY_POSE, [model, buf + FR_POSE])?;

    // The spine: twist, tilt, and the pelvis hung from it.
    let twist = rdf(c, r.wrapping_add(R_TWIST));
    if !twist.eq_s(FpuF32::ZERO) {
        let bone = spine_twist(c, r, buf)?;
        let spine_model = rd32(c, r.wrapping_add(R_MODEL));
        let tilt = rdf(c, r.wrapping_add(R_TILT));
        if FpuF32::ZERO.lt(tilt) {
            let up = rdq(c, r.wrapping_add(R_UP));
            let lifted = vscale(up, vu(tilt));
            let twist = rdf(c, r.wrapping_add(R_TWIST));
            let moved = vscale(lifted, vu(twist));
            let mut rec = bone_rec(c, spine_model, bone);
            let at = rec_pos(&rec);
            let new = vadd(at, moved);
            rec[..4].copy_from_slice(&new.map(|l| l.0));
            set_bone_rec(c, spine_model, bone, rec);
        }
        let model = rd32(c, r.wrapping_add(R_MODEL));
        rehang_pelvis(c, r, model, bone);
    }

    // The legs.
    let sub = gcall(c, GET_SUB_STATE, [r])?;
    if sub != SUB_STATE_NO_LEGS {
        let weight = rdf(c, r.wrapping_add(R_LEG_WEIGHT));
        if !weight.eq_s(FpuF32::ZERO) {
            let model = rd32(c, r.wrapping_add(R_MODEL));
            let index = rd32(c, r.wrapping_add(R_PELVIS_BONE));
            leg(c, r, buf, model, index, R_LEG_A)?;
            leg(c, r, buf, model, index, R_LEG_B)?;
        }
    }

    // The world matrix from the root transform (quaternion to rows), then the sphere tree.
    let rot = rdq(c, buf + FR_ROT);
    let pos = rdq(c, buf + FR_POS);
    let rows = quat_rows(rot);
    let world = r.wrapping_add(R_WORLD_MATRIX);
    wrq(c, world + 0x30, pos);
    wrq(c, world, rows[0]);
    wrq(c, world + 0x10, rows[1]);
    wrq(c, world + 0x20, rows[2]);
    let model = rd32(c, r.wrapping_add(R_MODEL));
    release_bones(c, model);
    gcall(c, UPDATE_SPHERE_TREE, [r])?;
    Ok(())
}

/// Root bones `+0x8a0` and `+0x8a4`: offsets reset to the pivot, rotations to the identity (each
/// store reloads the model and the bone index, as the old body did).
fn reset_root_bones(c: &mut Cpu, r: u32) {
    for (index_at, table, src) in [
        (R_SPINE_BONE, M_BONE_OFFSETS, PIVOT),
        (R_SPINE_BONE, M_BONE_ROTATIONS, IDENTITY_QUAT),
        (R_PELVIS_BONE, M_BONE_OFFSETS, PIVOT),
        (R_PELVIS_BONE, M_BONE_ROTATIONS, IDENTITY_QUAT),
    ] {
        let model = rd32(c, r.wrapping_add(R_MODEL));
        let index = rd32(c, r.wrapping_add(index_at));
        let q = rdq(c, src);
        set_pose_q(c, model, table, index, q);
    }
}

/// The spine twist: the bone `+0x8a0` turns about `+0x390 x its x axis` by `+0x2bc` times the
/// angle between them (`asin` of the axis length, mirrored when the dot product is negative);
/// nothing happens when the axis is too short. Returns the bone (its index).
fn spine_twist(c: &mut Cpu, r: u32, buf: u32) -> R<u32> {
    let model = rd32(c, r.wrapping_add(R_MODEL));
    let index = rd32(c, r.wrapping_add(R_SPINE_BONE));
    let bone = index;
    let rec = bone_rec(c, model, bone);
    let min_len = lit(c, LIT_MIN_LEN);

    // The bone's x axis (the first matrix column of its quaternion), in the order the compiler
    // scheduled it: (1 - 2 (qy qy + qz qz), 2 (qx qy + qw qz), 2 (qx qz - qw qy), 0).
    let qy = FpuF32(rec[5]);
    let qz = FpuF32(rec[6]);
    let qx = FpuF32(rec[4]);
    let qw = FpuF32(rec[7]);
    let yy = qy * qy;
    let zz = qz * qz;
    let xz = qx * qz;
    let wy = qw * qy;
    let yy_zz = yy + zz;
    let xy = qx * qy;
    let wz = qw * qz;
    let xz_wy = xz - wy;
    let yy_zz = yy_zz + yy_zz;
    let xy_wz = xy + wz;
    let z = xz_wy + xz_wy;
    let x = FpuF32::ONE - yy_zz;
    let y = xy_wz + xy_wz;
    let axis: V4 = [vu(x), vu(y), vu(z), VuF32::ZERO];

    // The turn axis `+0x390 x axis`, its length through the VU's `sqrt`.
    let target = rdq(c, r.wrapping_add(R_TWIST_TARGET));
    let turn = vcross(target, axis);
    let len = VuF32::sqrt(vdot(turn, turn));
    // The old body moves Q (the length) into `f12` for the compare and leaves it there.
    c.f[12] = len.0;
    if !min_len.lt(FpuF32(len.0)) {
        return Ok(bone);
    }

    // Unit turn axis (`div` into Q, then a vector times Q), and which way the axes lean.
    let q = VuF32::div(VuF32::ONE, len);
    let unit = vscale(turn, q);
    let target = rdq(c, r.wrapping_add(R_TWIST_TARGET));
    let along = FpuF32(vdot(target, axis).0);
    let behind = along.lt(FpuF32::ZERO);
    let reach = FpuF32(len.0).min(FpuF32::ONE);

    // angle = (asin -/+ the offset) * twist * 0.5, then sin and cos through the guest helper.
    c.f[12] = reach.0;
    gcall(c, MATH_ASIN, [0u32; 0])?;
    let asin = FpuF32(c.f[0]);
    let (angle, at) = if behind {
        let offset = lit(c, LIT_ANGLE_BEHIND);
        let twist = rdf(c, r.wrapping_add(R_TWIST));
        let t = (asin - offset) * twist;
        (t * HALF, buf + FR_SIN_COS_BEHIND)
    } else {
        let offset = lit(c, LIT_ANGLE_AHEAD);
        let twist = rdf(c, r.wrapping_add(R_TWIST));
        let t = (offset - asin) * twist;
        (t * HALF, buf + FR_SIN_COS_AHEAD)
    };
    c.f[12] = angle.0;
    gcall(c, MATH_SIN_COS, [at, at + 4])?;
    let sin = rdf(c, at);
    let cos = rdf(c, at + 4);

    // The twist quaternion `(sin * unit, cos)` times the bone's rotation.
    let twist_q: V4 = [
        vu(sin * FpuF32(unit[0].0)),
        vu(sin * FpuF32(unit[1].0)),
        vu(sin * FpuF32(unit[2].0)),
        vu(cos),
    ];
    // The callees above (`Math_ASin`, `Math_SinCos`) do not touch the skeleton: `rec` is current.
    let mut rec = rec;
    let new = qmul(twist_q, rec_rot(&rec));
    rec[4..].copy_from_slice(&new.map(|l| l.0));
    set_bone_rec(c, model, bone, rec);
    Ok(bone)
}

/// The pelvis (`+0x8a4`) re-hung from the twisted spine bone: rotation `bone.rot (x) local rot`,
/// position `bone.pos + rotate(bone.rot, scaled offset - pivot)`. `bone` is the spine bone's index.
fn rehang_pelvis(c: &mut Cpu, r: u32, model: u32, bone: u32) {
    let index = rd32(c, r.wrapping_add(R_PELVIS_BONE));
    let scale = [
        rdf(c, model.wrapping_add(M_SCALE)),
        rdf(c, model.wrapping_add(M_SCALE + 4)),
        rdf(c, model.wrapping_add(M_SCALE + 8)),
        rdf(c, model.wrapping_add(M_SCALE + 12)),
    ];
    let offset = pose_q(c, model, M_BONE_OFFSETS, index).map(|l| FpuF32(l.0));
    let scaled: V4 = [
        vu(offset[0] * scale[0]),
        vu(offset[1] * scale[1]),
        vu(offset[2] * scale[2]),
        vu(offset[3] * scale[3]),
    ];
    let local = pose_q(c, model, M_BONE_ROTATIONS, index);
    let spine = bone_rec(c, model, bone);
    let bone_rot = rec_rot(&spine);
    let rot = qmul(bone_rot, local);
    let pivot = rdq(c, PIVOT);
    let rel = vsub(scaled, pivot);
    let turned = rotate_by_quat(bone_rot, rel);
    let bone_pos = rec_pos(&spine);
    let pos = vadd(turned, bone_pos);
    let mut dst = bone_rec(c, model, index);
    dst[..4].copy_from_slice(&pos.map(|l| l.0));
    dst[4..].copy_from_slice(&rot.map(|l| l.0));
    set_bone_rec(c, model, index, dst);
}

/// One leg: the hip target `pelvis (x) {offset (desc+0x10), rot (desc+0x20)}` in the frame
/// (`sp+0x60`: position, rotation, and the copies the old body left at `+0x80`, `+0x90`,
/// `+0xa0`), then `Rider_SolveLegIK(r, desc, &target)` with the leg weight in `f12`.
fn leg(c: &mut Cpu, r: u32, buf: u32, model: u32, pelvis_bone: u32, desc: u32) -> R<()> {
    let pelvis = bone_rec(c, model, pelvis_bone);
    let pelvis_rot = rec_rot(&pelvis);
    let local = rdq(c, r.wrapping_add(desc + LEG_ROTATION));
    let rot = qmul(pelvis_rot, local);
    let offset = rdq(c, r.wrapping_add(desc + LEG_OFFSET));
    let pivot = rdq(c, PIVOT);
    let rel = vsub(offset, pivot);
    let turned = rotate_by_quat(pelvis_rot, rel);
    let pelvis_pos = rec_pos(&pelvis);
    let pos = vadd(turned, pelvis_pos);
    let target = buf + FR_LEG;
    wrq(c, target, pos);
    wrq(c, target + 0x10, rot);
    wrq(c, target + 0x20, pos);
    wrq(c, target + 0x30, rot);
    wrq(c, target + 0x40, pos);
    c.f[12] = rd32(c, r.wrapping_add(R_LEG_WEIGHT));
    release_bones(c, model);
    gcall(c, SOLVE_LEG_IK, [r, r.wrapping_add(desc), target])?;
    Ok(())
}

fn a_rider_update_skeleton(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_update_skeleton(c, arg(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] =
    &[(0x0011_eb98, a_rider_update_skeleton, "Rider_UpdateSkeleton")];

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{elf_image, Rng, DATA, SP};

    /// The gate word of this module's fakes and its magic.
    const GATE: u32 = DATA + 0x6580;
    const MAGIC: u32 = 0x5e07_0058;

    // Fixture data lives in `DATA+0x10000..0x40000`.
    /// The rider, the model, its bones and tables, the answers and data of the fakes.
    const THIS: u32 = DATA + 0x10000;
    const MODEL: u32 = DATA + 0x11000;
    const BONES: u32 = DATA + 0x11400;
    const OFFSETS: u32 = DATA + 0x11600;
    const ROTATIONS: u32 = DATA + 0x11700;
    const SPIN_SUB: u32 = DATA + 0x11800;
    const FX: u32 = DATA + 0x12000;
    /// Three answers of `Rider_GetSubState` (first, second, later calls) and its counter.
    const FX_SUB: u32 = FX;
    const FX_SUB_COUNT: u32 = FX + 0x10;
    /// What the spin and the lean helper write into the root transform (0x20 bytes each; a zero
    /// flag word leaves the transform alone).
    const FX_SPIN_XF: u32 = FX + 0x40;
    const FX_SPIN_ON: u32 = FX + 0x20;
    const FX_LEAN_XF: u32 = FX + 0x80;
    const FX_LEAN_ON: u32 = FX + 0x24;
    /// The record the fakes write what they were handed to (and its next-free pointer).
    const REC: u32 = DATA + 0x38000;
    const REC_NEXT: u32 = DATA + 0x37ff0;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn putq(c: &mut Cpu, a: u32, q: [u32; 4]) {
        for (i, w) in q.iter().enumerate() {
            c.bus.write32(a + 4 * i as u32, *w);
        }
    }

    /// Append words to the fakes' record.
    fn rec_words(c: &mut Cpu, words: &[u32]) {
        let mut p = c.bus.read32(REC_NEXT);
        if p == 0 {
            p = REC;
        }
        for w in words {
            c.bus.write32(p, *w);
            p += 4;
        }
        c.bus.write32(REC_NEXT, p);
    }

    /// Append `len` bytes of memory to the record.
    fn rec_mem(c: &mut Cpu, a: u32, len: u32) {
        let words: Vec<u32> = (0..len / 4).map(|i| c.bus.read32(a + 4 * i)).collect();
        rec_words(c, &words);
    }

    fn copy_mem(c: &mut Cpu, from: u32, to: u32, len: u32) {
        for i in 0..len / 4 {
            let w = c.bus.read32(from + 4 * i);
            c.bus.write32(to + 4 * i, w);
        }
    }

    fn reg32(c: &Cpu, r: usize) -> u32 {
        c.g[r][0] as u32
    }

    /// A float that depends only on `x` (finite, sign kept).
    fn float_of(x: u32) -> u32 {
        (x & 0x8000_0000) | 0x3f00_0000 | ((x >> 9) & 0x007f_ffff)
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:block)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    let v: u32 = $body;
                    $c.g[V0][0] = sx(v);
                    $c.pc = $c.g[RA][0] as u32;
                }
            )*

            /// Hook the fakes into the override slots (once per process) and open the gate
            /// for this machine.
            fn arm(c: &mut Cpu) {
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        // Rider_GetSubState: the first, second and later answers of the fixture.
        fake_sub_state s00 OVERRIDE_0011FEE8 f_0011fee8__generated |c| {
            let a0 = reg32(c, A0);
            let n = c.bus.read32(FX_SUB_COUNT);
            c.bus.write32(FX_SUB_COUNT, n + 1);
            rec_words(c, &[1, a0]);
            c.bus.read32(FX_SUB + 4 * n.min(2))
        }
        // RiderSpinSub_ApplyPoseRotation: records its arguments and the root transform, then
        // (when the fixture says so) rewrites the transform.
        fake_spin s01 OVERRIDE_00134DD0 f_00134dd0__generated |c| {
            let (a0, a1) = (reg32(c, A0), reg32(c, A1));
            rec_words(c, &[2, a0, a1]);
            rec_mem(c, a1, 0x20);
            if c.bus.read32(FX_SPIN_ON) != 0 {
                copy_mem(c, FX_SPIN_XF, a1, 0x20);
            }
            0
        }
        // Rider_UpdateBoardLean: the same.
        fake_lean s00 OVERRIDE_0011FA10 f_0011fa10__generated |c| {
            let (a0, a1) = (reg32(c, A0), reg32(c, A1));
            rec_words(c, &[3, a0, a1]);
            rec_mem(c, a1, 0x20);
            if c.bus.read32(FX_LEAN_ON) != 0 {
                copy_mem(c, FX_LEAN_XF, a1, 0x20);
            }
            0
        }
        // RiderModel_ApplyPose: records the model and the four pose quadwords.
        fake_apply_pose s10 OVERRIDE_00310200 f_00310200__generated |c| {
            let (a0, a1) = (reg32(c, A0), reg32(c, A1));
            rec_words(c, &[4, a0, a1]);
            rec_mem(c, a1, 0x40);
            0
        }
        // Math_Asin: a float from the argument in f0.
        fake_asin s10 OVERRIDE_0031C128 f_0031c128__generated |c| {
            let f12 = c.f[12];
            rec_words(c, &[5, f12]);
            c.f[0] = float_of(f12);
            0
        }
        // Math_SinCos: a sine and a cosine that depend on the angle, written through a0 and a1.
        fake_sin_cos s10 OVERRIDE_0031BE50 f_0031be50__generated |c| {
            let (sin_at, cos_at, f12) = (reg32(c, A0), reg32(c, A1), c.f[12]);
            rec_words(c, &[6, f12, sin_at, cos_at]);
            c.bus.write32(sin_at, 0x3e00_0000 | (f12 & 0xffff));
            c.bus.write32(cos_at, 0x3f40_0000 | ((f12 >> 3) & 0xffff));
            0
        }
        // Rider_SolveLegIK: records the arguments, the weight and the whole target frame.
        fake_leg_ik s00 OVERRIDE_0011F3D8 f_0011f3d8__generated |c| {
            let (a0, a1, a2, f12) = (reg32(c, A0), reg32(c, A1), reg32(c, A2), c.f[12]);
            rec_words(c, &[7, a0, a1, a2, f12]);
            rec_mem(c, a2, 0x50);
            0
        }
        // Rider_UpdateSphereTree: records the rider.
        fake_sphere_tree s00 OVERRIDE_00106828 f_00106828__generated |c| {
            let a0 = reg32(c, A0);
            rec_words(c, &[8, a0]);
            0
        }
    }

    fn old(c: &mut Cpu) {
        ssx3_ee::s00::f_0011eb98__generated(c);
    }

    fn new(c: &mut Cpu) {
        a_rider_update_skeleton(c);
    }

    /// A random float in `[-range, range)` (bits).
    fn rf(r: &mut Rng, range: f32) -> u32 {
        r.f32(range)
    }

    /// A random quadword with a roughly unit-sized body and a `w` lane.
    fn quad(r: &mut Rng, range: f32) -> [u32; 4] {
        [rf(r, range), rf(r, range), rf(r, range), rf(r, range)]
    }

    /// `Rider_UpdateSkeleton`. By seed: the first sub-state answer 5 (spin: 1 in 3) or another;
    /// the second and third answer 13 (1 in 4 each: no spin offset / no legs) or another; the
    /// spin input zero (1 in 4) or not; the root-reset flag set (2 in 3) or not; the twist zero
    /// (1 in 5, no spine work) or not; the tilt positive, zero or negative; the leg weight zero
    /// (1 in 6) or not; the twist target zero (1 in 7: the axis is too short) or random at a
    /// small or a large scale (the clamp of the length to 1 both ways); the dot product of the
    /// target and the bone axis of either sign (the mirrored and the plain angle); the spin
    /// helper and the lean helper rewriting the root transform or leaving it; an edge float in
    /// one lane of a vector, a quaternion or a scale for 1 in 17. The spine and pelvis bones are
    /// distinct and random (so the reset tables and the re-hang see both). Not reachable: a
    /// callee unwinding.
    #[test]
    fn rider_update_skeleton_boundary() {
        fakes::boundary_mapped(
            old,
            new,
            1200,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0058_0000 ^ 0x11eb98, 0);
                elf_image(c);
                arm(c);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                // The stack words the old body reads but never writes differ from the typed
                // frame's: zero the window.
                for a in (SP - 0x300..SP).step_by(4) {
                    put32(c, a, 0);
                }
                let edge = seed % 17 == 0;
                let scale = if seed % 2 == 0 { 0.3 } else { 3.0 };

                // The rider.
                for off in (0..0xb00).step_by(4) {
                    let w = r.next_u32();
                    put32(c, THIS + off, w);
                }
                let mut pos = quad(&mut r, 100.0);
                let mut rot = quad(&mut r, 1.0);
                if edge {
                    pos[(seed % 4) as usize] = r.edge_f32();
                    rot[((seed / 4) % 4) as usize] = r.edge_f32();
                }
                putq(c, THIS + R_POS, pos);
                putq(c, THIS + R_ROT, rot);
                let root_pos = quad(&mut r, 100.0);
                let root_rot = quad(&mut r, 1.0);
                putq(c, THIS + R_ROOT_POS, root_pos);
                putq(c, THIS + R_ROOT_ROT, root_rot);
                put32(
                    c,
                    THIS + R_RESET_ROOT,
                    if seed % 3 == 0 { 0 } else { 1 + seed },
                );
                let spin = if seed % 4 == 0 { 0 } else { rf(&mut r, 2.0) };
                put32(c, THIS + R_SPIN, spin);
                let twist = if seed % 5 == 0 { 0 } else { rf(&mut r, 1.5) };
                put32(c, THIS + R_TWIST, twist);
                let tilt = match seed % 3 {
                    0 => rf(&mut r, 1.0) & 0x7fff_ffff,
                    1 => 0,
                    _ => rf(&mut r, 1.0) | 0x8000_0000,
                };
                put32(c, THIS + R_TILT, tilt);
                let weight = if seed % 6 == 0 { 0 } else { rf(&mut r, 1.0) };
                put32(c, THIS + R_LEG_WEIGHT, weight);
                let up = quad(&mut r, 1.0);
                putq(c, THIS + R_UP, up);
                let target = if seed % 7 == 0 {
                    [0, 0, 0, 0]
                } else {
                    let mut t = quad(&mut r, scale);
                    t[3] = 0;
                    t
                };
                putq(c, THIS + R_TWIST_TARGET, target);
                put32(c, THIS + R_SPIN_SUB, SPIN_SUB);
                put32(c, THIS + R_MODEL, MODEL);
                let spine = seed % 4;
                let pelvis = 4 + (seed / 4) % 4;
                put32(c, THIS + R_SPINE_BONE, spine);
                put32(c, THIS + R_PELVIS_BONE, pelvis);
                for desc in [R_LEG_A, R_LEG_B] {
                    let offset = quad(&mut r, 20.0);
                    let rotation = quad(&mut r, 1.0);
                    putq(c, THIS + desc + LEG_OFFSET, offset);
                    putq(c, THIS + desc + LEG_ROTATION, rotation);
                }

                // The model.
                put32(c, MODEL + M_BONE_OFFSETS, OFFSETS);
                c.note_block(OFFSETS, 16 * 8);
                put32(c, MODEL + M_BONE_ROTATIONS, ROTATIONS);
                c.note_block(ROTATIONS, 16 * 8);
                put32(c, MODEL + M_BONES, BONES);
                c.note_block(BONES, 32 * 8);
                for i in 0..4 {
                    let mut s = rf(&mut r, 2.0);
                    if edge && i == (seed / 17) % 4 {
                        s = r.edge_f32();
                    }
                    put32(c, MODEL + M_SCALE + 4 * i, s);
                }
                for b in 0..8u32 {
                    let p = quad(&mut r, 50.0);
                    putq(c, BONES + 32 * b, p);
                    let mut q = quad(&mut r, 1.0);
                    if edge && b == spine {
                        q[((seed / 17) % 4) as usize] = r.edge_f32();
                    }
                    putq(c, BONES + 32 * b + BONE_ROT, q);
                    let o = quad(&mut r, 10.0);
                    putq(c, OFFSETS + 16 * b, o);
                    let l = quad(&mut r, 1.0);
                    putq(c, ROTATIONS + 16 * b, l);
                }

                // The fakes' answers and data.
                put32(c, FX_SUB, if seed % 3 == 0 { 5 } else { seed % 7 });
                put32(
                    c,
                    FX_SUB + 4,
                    if (seed / 3) % 4 == 0 { 0xd } else { seed % 5 },
                );
                put32(
                    c,
                    FX_SUB + 8,
                    if (seed / 5) % 4 == 0 {
                        0xd
                    } else {
                        1 + seed % 3
                    },
                );
                put32(c, FX_SUB_COUNT, 0);
                put32(c, FX_SPIN_ON, (seed / 2 % 2 == 0) as u32);
                put32(c, FX_LEAN_ON, (seed / 3 % 2 == 0) as u32);
                for i in 0..2 {
                    let q = quad(&mut r, 1.0);
                    putq(c, FX_SPIN_XF + 16 * i, q);
                    let q = quad(&mut r, 1.0);
                    putq(c, FX_LEAN_XF + 16 * i, q);
                }
                c.g[A0][0] = sx(THIS);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
