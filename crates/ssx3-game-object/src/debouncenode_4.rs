//! `debouncenode_4` (object), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-debouncenode-4`): the conveyor node's intersect-info update and the 3D crowd
//! group matrix builder.
//!
//! The conveyor node, its hit record, instance/model/bone table and the crowd owner, group, entry
//! list, source items and output matrix array stay in guest RAM at their real layouts through the
//! named offsets below. Calls into code that is still register-level (`World_GetInstance`) go
//! through `call_full` by address with zero argument lanes (it is a no-argument `gp` getter), and
//! the conveyor's vtable getter goes through `call_full` with the computed `this` and zero
//! trailing lanes.
//!
//! `Conveyor_Render` (0x00343588) is native: the visibility test and box cull go through the shared
//! graphics-manager helpers (`deadfadenode::instance_visible`, `view_cull`), whose view-data buffer
//! is a `with_stack` buffer of the old frame's size (`0x60` bytes) lent to the slot-43 and slot-93
//! calls and not read back; the draw (slot 96) gets the global matrix with the belt's UV scroll in
//! its translation row's `x`/`y`.
//!
//! Floats: `Conveyor_v42` performs the PS2 VU0 matrix/vector operations (`vmula`/`vmadda`/
//! `vmadd`, `vsub`, `vadd`, `vmul`, `vsqrt`, `vrsqrt`, `vopmula`/`vopmsub`) through [`VuF32`], and
//! its flagged-path division through [`FpuF32::div`]; `CrowdMan3d_GroupBuildMatrices` multiplies
//! its matrices with the same VU0 MAC operation order on [`VuF32`] and scales translation rows
//! with [`FpuF32`] `mul_s`. Both publish the old VF1..VF15/ACC/Q leftovers at the old write points
//! through `ps2f::vu0_scratch` (including the partial lane masks and the `qmtc2` VF3 lane layout
//! from the `mfc1` GPR state).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them, VU0 MAC/clip flags, event back-edge delivery
//! timing (native code charges no cycles, so the 60 Hz boundary fixtures never make an event due),
//! the VU0 registers vf1..vf4 the old inline matrix copy left, and incidental `v0` leftovers of these void functions. Kernel services: none.

use crate::abi::{arg, arg64};
use crate::call::{call_ptr, gcall, Unwound, JOB_RA};
use crate::deadfadenode::{
    copy_global_matrix, instance_visible, view_cull, with_stack, write_boxes, GFX_VTABLE,
    GP_GRAPHICS, GP_WORLD, RENDER_FRAME,
};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::{vu0_scratch, FpuF32, Vec4, VuF32};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. --------------------------------------------------

/// `World_GetInstance()` (0x2d1bd8): the no-argument `gp` getter returning the world cell.
const WORLD_GET_INSTANCE: u32 = 0x002d_1bd8;

// --- Guest layouts and constants. --------------------------------------------------------------

// Conveyor node (`Conveyor_v42`).
const NODE_VTABLE: u32 = 0x0c;
const NODE_INSTANCE: u32 = 0x18;
const CONVEYOR_PUSH: u32 = 0x1c;
const CONVEYOR_FLAGS: u32 = 0x20;
/// The belt's UV scroll, written into the draw matrix's translation row.
const CONVEYOR_SCROLL_U: u32 = 0x40;
const CONVEYOR_SCROLL_V: u32 = 0x44;
const VT_GET_WORLD: u32 = 0xc0;
const VT_GET_WORLD_FN: u32 = 0xc4;
const INST_MODEL: u32 = 0x80;
const MODEL_BONES: u32 = 8;
const BONE_STRIDE: u32 = 0x10;
const BONE_MATRIX: u32 = 0x0c;
const HIT_POS: u32 = 0x00;
const HIT_V1: u32 = 0x10;
const HIT_V2: u32 = 0x20;
const HIT_V3: u32 = 0x30;
const HIT_INDEX: u32 = 0x5c;
/// The constant vector `D_004FF150` read by the unflagged branch.
const AXIS_D: u32 = 0x004f_f150;
/// The conveyor chain loop's event back edge.
const CONVEYOR_LOOP_HEAD: u32 = 0x0034_31e0;

// Crowd block (`CrowdMan3d_GroupBuildMatrices`).
const CROWD_ID: u32 = 0x04;
const CROWD_OUT: u32 = 0x1e8;
const CROWD_SRC: u32 = 0x1ec;
const CROWD_GROUP: u32 = 0x1f0;
const GROUP_COUNT: u32 = 0x04;
const GROUP_LIST: u32 = 0x08;
const ENTRY_PARENT: u32 = 0x00;
const ENTRY_FLAG: u32 = 0x08;
const ENTRY_MATRIX: u32 = 0x0c;
const ENTRY_STRIDE: u32 = 0x10;
const WORLD_SETS: u32 = 0x08;
const SET_REFS: u32 = 0x1c;
const INST_SCALE: u32 = 0x84;
const SRC_MATRIX: u32 = 0x90;
const SRC_STRIDE: u32 = 0xd0;
const OUT_STRIDE: u32 = 0x40;
const MATRIX_ROW: u32 = 0x10;
const MATRIX_ROW3: u32 = 0x30;
/// The crowd loop's event back edge.
const CROWD_LOOP_HEAD: u32 = 0x0034_4b50;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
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

/// A quadword store (`sq`/`sqc2`: the low four address bits are ignored).
fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

/// The four rows of the matrix at `mat`.
fn rows_at(c: &mut Cpu, mat: u32) -> [V4; 4] {
    [
        rdq(c, mat),
        rdq(c, mat.wrapping_add(MATRIX_ROW)),
        rdq(c, mat.wrapping_add(2 * MATRIX_ROW)),
        rdq(c, mat.wrapping_add(3 * MATRIX_ROW)),
    ]
}

fn write_matrix(c: &mut Cpu, base: u32, rows: [V4; 4]) {
    for (k, row) in rows.into_iter().enumerate() {
        wrq(c, base.wrapping_add(MATRIX_ROW * k as u32), row);
    }
}

fn vec4(v: V4) -> Vec4 {
    Vec4 {
        x: v[0],
        y: v[1],
        z: v[2],
        w: v[3],
    }
}

fn leave_vf(c: &mut Cpu, reg: usize, v: V4) {
    vu0_scratch::set_vf(c, reg, 0b1111, vec4(v));
}

fn leave_vf_lanes(c: &mut Cpu, reg: usize, dest: u8, v: V4) {
    vu0_scratch::set_vf(c, reg, dest, vec4(v));
}

fn leave_acc(c: &mut Cpu, v: V4) {
    vu0_scratch::set_acc(c, 0b1111, vec4(v));
}

fn leave_acc_lanes(c: &mut Cpu, dest: u8, v: V4) {
    vu0_scratch::set_acc(c, dest, vec4(v));
}

/// Publish the VF1..VF4 rows a plain VU0 matrix copy leaves.
fn leave_copy(c: &mut Cpu, rows: [V4; 4]) {
    for (k, row) in rows.into_iter().enumerate() {
        leave_vf(c, 1 + k, row);
    }
}

/// The rows `rows` weighted by the four lanes of `v`: the old VU0 `mula`/`madda`/`madda`/`madd`
/// sequence, returning the result and the accumulator after the first three products.
fn row_combine_acc(rows: [V4; 4], v: V4) -> (V4, V4) {
    let mut out = [VuF32::ZERO; 4];
    let mut acc3 = [VuF32::ZERO; 4];
    for l in 0..4 {
        let acc = rows[0][l] * v[0];
        let acc = VuF32::madd(acc, rows[1][l], v[1]);
        let acc = VuF32::madd(acc, rows[2][l], v[2]);
        acc3[l] = acc;
        out[l] = VuF32::madd(acc, rows[3][l], v[3]);
    }
    (out, acc3)
}

/// The VU0 matrix product (`a` rows weighted by each `b` row), the old asm's `d = b * a`,
/// publishing the VF4..VF15/ACC scratch and the VF1..VF4 result copies.
fn vu_mat_mul(c: &mut Cpu, a: [V4; 4], b: [V4; 4]) -> [V4; 4] {
    for k in 0..4 {
        leave_vf(c, 4 + k, a[k]);
        leave_vf(c, 8 + k, b[k]);
    }
    let mut result = [[VuF32::ZERO; 4]; 4];
    let mut acc = [VuF32::ZERO; 4];
    for k in 0..4 {
        let (row, row_acc) = row_combine_acc(a, b[k]);
        result[k] = row;
        if k == 3 {
            acc = row_acc;
        }
    }
    for k in 0..4 {
        leave_vf(c, 12 + k, result[k]);
    }
    leave_acc(c, acc);
    leave_copy(c, result);
    result
}

fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

fn vscale(a: V4, s: VuF32) -> V4 {
    [a[0] * s, a[1] * s, a[2] * s, a[3] * s]
}

/// The VU0 cross product `a x b` with w lane zero, plus the `opmula` ACC product vector.
fn vcross_parts(a: V4, b: V4) -> (V4, V4) {
    let opm = [a[1] * b[2], a[2] * b[0], a[0] * b[1], VuF32::ZERO];
    let cross = [
        VuF32::msub(opm[0], b[1], a[2]),
        VuF32::msub(opm[1], b[2], a[0]),
        VuF32::msub(opm[2], b[0], a[1]),
        VuF32::ZERO,
    ];
    (cross, opm)
}

/// The old `vaddw.x vf6; vmul.xyzw vf4; vadday/vmaddaz/vmaddw` squared-length sequence: returns
/// the dot product and publishes the partial VF6.x / VF4 / ACC.x writes.
fn vu_length_dot(c: &mut Cpu, v: V4) -> VuF32 {
    leave_vf_lanes(
        c,
        6,
        0b1000,
        [VuF32::ONE, VuF32::ZERO, VuF32::ZERO, VuF32::ZERO],
    );
    let p = [v[0] * v[0], v[1] * v[1], v[2] * v[2], v[3] * v[3]];
    leave_vf(c, 4, p);
    let acc0 = p[0] + p[1];
    leave_acc_lanes(c, 0b1000, [acc0, VuF32::ZERO, VuF32::ZERO, VuF32::ZERO]);
    let acc1 = VuF32::madd(acc0, VuF32::ONE, p[2]);
    leave_acc_lanes(c, 0b1000, [acc1, VuF32::ZERO, VuF32::ZERO, VuF32::ZERO]);
    let dot = VuF32::madd(acc1, VuF32::ONE, p[3]);
    leave_vf_lanes(c, 4, 0b1000, [dot, VuF32::ZERO, VuF32::ZERO, VuF32::ZERO]);
    dot
}

/// The four lanes `qmtc2 rt, vf3` writes after `mfc1 rt, f0`: `rt`'s low half is
/// `sx(bits)` and its upper half is the untouched GPR upper half `c.g[V1][1]`.
fn qmtc2_vf3(c: &Cpu, bits: u32) -> V4 {
    let lo = sx(bits);
    let hi = c.g[V1][1];
    [
        VuF32(lo as u32),
        VuF32((lo >> 32) as u32),
        VuF32(hi as u32),
        VuF32((hi >> 32) as u32),
    ]
}

/// Scale a translation row's x/y/z by `scale` and its w lane by `1.0` (the old scalar FPU
/// `mul_s` sequence with the `1.0f` fourth stack word).
fn scale_translation(row: V4, scale: FpuF32) -> V4 {
    [
        VuF32((FpuF32(row[0].0) * scale).0),
        VuF32((FpuF32(row[1].0) * scale).0),
        VuF32((FpuF32(row[2].0) * scale).0),
        VuF32((FpuF32(row[3].0) * FpuF32::ONE).0),
    ]
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- Conveyor_v42. ----------------------------------------------------------------------------

/// `void Conveyor_v42(Conveyor* self, Hit* hit)` (0x343130, `cConveyorNode_updateIntersectInfo`):
/// for a non-negative hit bone, build the bone chain's world matrix from the node's bone table
/// and the virtual world matrix at vtable `+0xc0/+0xc4`, then add the push as a torque and
/// impulse to `hit->v2`/`hit->v3` (flagged bone) or a scaled cross torque to `hit->v2` (unflagged).
pub fn conveyor_v42(c: &mut Cpu, this_full: u64, hit_full: u64) -> R<()> {
    let this = this_full as u32;
    let hit = hit_full as u32;
    let index_word = c.lw(hit.wrapping_add(HIT_INDEX));
    if (index_word as i64) < 0 {
        return Ok(());
    }
    let index = index_word as u32;

    let vt = rd32(c, this.wrapping_add(NODE_VTABLE));
    let delta = c.lh(vt.wrapping_add(VT_GET_WORLD)) as u32;
    let target = rd32(c, vt.wrapping_add(VT_GET_WORLD_FN));
    let a0 = sx(this.wrapping_add(delta));
    let world = call_full(c, target, [a0, 0, 0, 0, 0, 0, 0, 0])? as u32;

    let instance = rd32(c, this.wrapping_add(NODE_INSTANCE));
    let model = rd32(c, instance.wrapping_add(INST_MODEL));
    let bones = rd32(c, model.wrapping_add(MODEL_BONES));
    let first = bones.wrapping_add(index.wrapping_mul(BONE_STRIDE));
    let mat = rd32(c, first.wrapping_add(BONE_MATRIX));
    let mut m = rows_at(c, mat);
    leave_copy(c, m);

    let mut next_word = c.lw(first);
    while next_word != u64::MAX {
        let bone_entry = bones.wrapping_add((next_word as u32).wrapping_mul(BONE_STRIDE));
        let bone_mat = rd32(c, bone_entry.wrapping_add(BONE_MATRIX));
        let bone = rows_at(c, bone_mat);
        m = vu_mat_mul(c, bone, m);
        next_word = c.lw(bone_entry);
        if next_word != u64::MAX && event_due(c) {
            deliver_event_here(c, CONVEYOR_LOOP_HEAD);
        }
    }

    let world_rows = rows_at(c, world);
    let m = vu_mat_mul(c, world_rows, m);
    let flag = c.lb(this.wrapping_add(CONVEYOR_FLAGS).wrapping_add(index)) as i32;
    if flag != 0 {
        let pos = rdq(c, hit.wrapping_add(HIT_POS));
        leave_vf(c, 3, pos);
        leave_vf(c, 4, m[3]);
        let d = vsub(pos, m[3]);
        leave_vf(c, 5, d);
        let strength = rdf(c, this.wrapping_add(CONVEYOR_PUSH));
        leave_vf(c, 3, d);
        let dot = vu_length_dot(c, d);
        let length = VuF32::sqrt(dot);
        vu0_scratch::set_q(c, length);
        let scale_bits = FpuF32(strength.0).div(FpuF32(length.0)).0;
        let v1 = rdq(c, hit.wrapping_add(HIT_V1));
        leave_vf(c, 4, v1);
        let vf3 = qmtc2_vf3(c, scale_bits);
        leave_vf(c, 3, vf3);
        let k = vscale(v1, VuF32(scale_bits));
        leave_vf(c, 5, k);
        leave_vf(c, 4, d);
        leave_vf(c, 5, k);
        let (w, opm) = vcross_parts(d, k);
        leave_acc_lanes(c, 0b1110, opm);
        leave_vf(c, 6, w);
        let v2 = rdq(c, hit.wrapping_add(HIT_V2));
        leave_vf(c, 3, v2);
        leave_vf(c, 4, w);
        let sum2 = vadd(v2, w);
        leave_vf(c, 5, sum2);
        wrq(c, hit.wrapping_add(HIT_V2), sum2);
        let v3 = rdq(c, hit.wrapping_add(HIT_V3));
        leave_vf(c, 3, v3);
        leave_vf(c, 4, k);
        let sum3 = vadd(v3, k);
        leave_vf(c, 5, sum3);
        wrq(c, hit.wrapping_add(HIT_V3), sum3);
    } else {
        let axis = rdq(c, AXIS_D);
        leave_vf(c, 8, axis);
        for k in 0..4 {
            leave_vf(c, 4 + k, m[k]);
        }
        let (d_raw, acc) = row_combine_acc(m, axis);
        leave_vf(c, 12, d_raw);
        leave_acc(c, acc);
        leave_vf(c, 3, d_raw);
        let dot = vu_length_dot(c, d_raw);
        let inv = VuF32::rsqrt(VuF32::ONE, dot);
        vu0_scratch::set_q(c, inv);
        let d_norm = vscale(d_raw, inv);
        leave_vf(c, 5, d_norm);
        leave_vf(c, 4, d_norm);
        let v1 = rdq(c, hit.wrapping_add(HIT_V1));
        leave_vf(c, 5, v1);
        let (cross, opm) = vcross_parts(d_norm, v1);
        leave_acc_lanes(c, 0b1110, opm);
        leave_vf(c, 6, cross);
        let strength = VuF32(rd32(c, this.wrapping_add(CONVEYOR_PUSH)));
        leave_vf(c, 4, cross);
        let vf3 = qmtc2_vf3(c, strength.0);
        leave_vf(c, 3, vf3);
        let k = vscale(cross, strength);
        leave_vf(c, 5, k);
        let v2 = rdq(c, hit.wrapping_add(HIT_V2));
        leave_vf(c, 3, v2);
        leave_vf(c, 4, k);
        let sum = vadd(v2, k);
        leave_vf(c, 5, sum);
        wrq(c, hit.wrapping_add(HIT_V2), sum);
    }
    Ok(())
}

// --- CrowdMan3d_GroupBuildMatrices. -----------------------------------------------------------

/// `void CrowdMan3d_GroupBuildMatrices(CrowdOwner* self)` (0x344aa0): resolve the instance scale
/// through `World_GetInstance() -> world -> sets[id & 0xff] -> refs[id >> 8]`, then build each
/// group entry's 0x40-byte output matrix (direct copy with its translation row scaled, or the
/// scaled local matrix multiplied by the already-built parent matrix).
pub fn crowd_man3d_group_build_matrices(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let group = rd32(c, this.wrapping_add(CROWD_GROUP));
    let list = rd32(c, group.wrapping_add(GROUP_LIST));

    let cell = call_full(c, WORLD_GET_INSTANCE, [0; 8])? as u32;
    let world = rd32(c, cell);
    let id = rd32(c, this.wrapping_add(CROWD_ID));
    let sets = rd32(c, world.wrapping_add(WORLD_SETS));
    let set = rd32(c, sets.wrapping_add((id & 0xff).wrapping_shl(2)));
    let instance = if set == 0 {
        0
    } else {
        let refs = rd32(c, set.wrapping_add(SET_REFS));
        let ref_word = rd32(c, refs.wrapping_add((id >> 8).wrapping_shl(2)));
        let model = (ref_word as u32) >> 8;
        if model != 0 {
            model.wrapping_shl(2)
        } else {
            0
        }
    };
    let scale = rdf(c, instance.wrapping_add(INST_SCALE));

    let group = rd32(c, this.wrapping_add(CROWD_GROUP));
    let count = c.lw(group.wrapping_add(GROUP_COUNT)) as i64;
    if count <= 0 {
        return Ok(());
    }

    let mut entry_ptr = list;
    let mut out_off: u32 = 0;
    let mut src_t2: u32 = 0;
    let mut src_t3: u32 = 0;
    let mut i: u32 = 0;
    loop {
        let flag_word = c.lw(entry_ptr.wrapping_add(ENTRY_FLAG));
        let parent_word = c.lw(entry_ptr.wrapping_add(ENTRY_PARENT));
        let parent_off = (parent_word as u32).wrapping_shl(6);
        let flagged = flag_word != 0;
        let is_root = parent_word == u64::MAX;

        if !flagged {
            if is_root {
                let out = rd32(c, this.wrapping_add(CROWD_OUT));
                let mat = rd32(c, entry_ptr.wrapping_add(ENTRY_MATRIX));
                let rows = rows_at(c, mat);
                leave_copy(c, rows);
                write_matrix(c, out.wrapping_add(out_off), rows);
                let out = rd32(c, this.wrapping_add(CROWD_OUT));
                let dst = out.wrapping_add(out_off);
                let row3 = rdq(c, dst.wrapping_add(MATRIX_ROW3));
                wrq(
                    c,
                    dst.wrapping_add(MATRIX_ROW3),
                    scale_translation(row3, scale),
                );
            } else {
                let mat = rd32(c, entry_ptr.wrapping_add(ENTRY_MATRIX));
                let rows = rows_at(c, mat);
                let local = [rows[0], rows[1], rows[2], scale_translation(rows[3], scale)];
                let out = rd32(c, this.wrapping_add(CROWD_OUT));
                let parent = rows_at(c, out.wrapping_add(parent_off));
                let product = vu_mat_mul(c, parent, local);
                let out = rd32(c, this.wrapping_add(CROWD_OUT));
                write_matrix(c, out.wrapping_add(out_off), product);
            }
        } else if is_root {
            let src = rd32(c, this.wrapping_add(CROWD_SRC));
            src_t2 = src_t2.wrapping_add(SRC_STRIDE);
            let out = rd32(c, this.wrapping_add(CROWD_OUT));
            let src_item = src.wrapping_add(src_t3);
            let dst = out.wrapping_add(out_off);
            src_t3 = src_t3.wrapping_add(SRC_STRIDE);
            let rows = rows_at(c, src_item.wrapping_add(SRC_MATRIX));
            leave_copy(c, rows);
            write_matrix(c, dst, rows);
            let out = rd32(c, this.wrapping_add(CROWD_OUT));
            let dst = out.wrapping_add(out_off);
            let row3 = rdq(c, dst.wrapping_add(MATRIX_ROW3));
            wrq(
                c,
                dst.wrapping_add(MATRIX_ROW3),
                scale_translation(row3, scale),
            );
        } else {
            let src = rd32(c, this.wrapping_add(CROWD_SRC));
            src_t3 = src_t3.wrapping_add(SRC_STRIDE);
            let src_item = src.wrapping_add(src_t2);
            src_t2 = src_t2.wrapping_add(SRC_STRIDE);
            let rows = rows_at(c, src_item.wrapping_add(SRC_MATRIX));
            let local = [rows[0], rows[1], rows[2], scale_translation(rows[3], scale)];
            let out = rd32(c, this.wrapping_add(CROWD_OUT));
            let parent = rows_at(c, out.wrapping_add(parent_off));
            let product = vu_mat_mul(c, parent, local);
            let out = rd32(c, this.wrapping_add(CROWD_OUT));
            write_matrix(c, out.wrapping_add(out_off), product);
        }

        i = i.wrapping_add(1);
        out_off = out_off.wrapping_add(OUT_STRIDE);
        let group = rd32(c, this.wrapping_add(CROWD_GROUP));
        let count_now = c.lw(group.wrapping_add(GROUP_COUNT)) as i64;
        let more = (sx(i) as i64) < count_now;
        entry_ptr = entry_ptr.wrapping_add(ENTRY_STRIDE);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, CROWD_LOOP_HEAD);
        }
    }
    Ok(())
}

// --- Conveyor_Render (0x343588). ---------------------------------------------------------------

/// `void Conveyor_Render(Conveyor* self)` (0x343588, `cConveyorNode_render`): when the instance is
/// visible and the graphics manager's box test does not cull its box (`inst+0x60..0x74`), draw it
/// through slot 96 with the global matrix whose translation row `x`/`y` are the belt's UV scroll
/// (`self+0x40`, `self+0x44`), `a2 = 0` and `t0 = 2`.
pub fn conveyor_render(c: &mut Cpu, this: u32) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let cell = rd32(c, gp.wrapping_add(GP_WORLD));
    let inst = rd32(c, this.wrapping_add(NODE_INSTANCE));
    let table = rd32(c, cell);
    if !instance_visible(c, inst, table) {
        return Ok(());
    }
    let gfx = rd32(c, gp.wrapping_add(GP_GRAPHICS));
    with_stack(c, RENDER_FRAME, |c, buf| {
        let inst = rd32(c, this.wrapping_add(NODE_INSTANCE));
        let mut b = [0u32; 6];
        for (i, w) in b.iter_mut().enumerate() {
            *w = rd32(c, inst.wrapping_add(0x60 + 4 * i as u32));
        }
        write_boxes(c, buf, [b[0], b[1], b[2]], [b[3], b[4], b[5]]);
        if view_cull(c, gfx, buf)? == 1 {
            return Ok(());
        }
        copy_global_matrix(c, buf);
        let u = rd32(c, this.wrapping_add(CONVEYOR_SCROLL_U));
        let v = rd32(c, this.wrapping_add(CONVEYOR_SCROLL_V));
        c.sw(buf.wrapping_add(0x30), u as u64);
        c.sw(buf.wrapping_add(0x34), v as u64);
        let vt = rd32(c, gfx.wrapping_add(GFX_VTABLE));
        let draw_this = gfx.wrapping_add(c.lh(vt.wrapping_add(0x300)) as u32);
        let draw_fn = rd32(c, vt.wrapping_add(0x304));
        let inst = rd32(c, this.wrapping_add(NODE_INSTANCE));
        gcall(c, draw_fn, [draw_this, inst, 0, buf, 2])?;
        Ok(())
    })
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_conveyor_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = conveyor_render(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_conveyor_v42(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = conveyor_v42(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_crowd_man3d_group_build_matrices(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = crowd_man3d_group_build_matrices(c, arg64(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0034_3130, a_conveyor_v42, "Conveyor_v42"),
    (0x0034_3588, a_conveyor_render, "Conveyor_Render"),
    (
        0x0034_4aa0,
        a_crowd_man3d_group_build_matrices,
        "CrowdMan3d_GroupBuildMatrices",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row `debouncenode_4`).
    const GATE: u32 = DATA + 0x2b60;
    const MAGIC: u32 = 0x5e22_0007;

    /// `fake_world_get_instance`'s answer (64-bit, so high bits exercise the old body's `u32`
    /// truncation).
    const CFG_RET: u32 = DATA + 0x2b80;

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write32(GATE, MAGIC);
        r
    }

    fn float_word(r: &mut Rng, seed: u32, i: u32) -> u32 {
        if seed.wrapping_add(i) % 3 == 0 {
            r.edge_f32()
        } else {
            r.f32(4.0)
        }
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => ((r.next_u32() as u64) << 32) & 0xffff_ffff_0000_0000,
        }
    }

    /// Gated fake of `World_GetInstance` (0x2d1bd8): answers the cell pointer stored in
    /// `CFG_RET`; falls back to the generated body when the gate is off.
    fn fake_world_get_instance(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_world_get_instance),
                ssx3_ee::s09::f_002d1bd8__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn arm() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s09::OVERRIDE_002D1BD8),
                fake_world_get_instance,
                prev_cell(fake_world_get_instance),
            );
        });
    }

    fn old_conveyor_v42(c: &mut Cpu) {
        ssx3_ee::s11::f_00343130__generated(c);
    }

    fn new_conveyor_v42(c: &mut Cpu) {
        a_conveyor_v42(c);
    }

    /// `Conveyor_v42` branches reached: negative hit index (early return); non-negative root
    /// bone (next == -1, loop skipped); loop chains of 1..4 bones; flagged bone (v2 + cross(d,k)
    /// and v3 + k) and unflagged bone (MatVec/Norm/Cross/v2 only); signed vtable delta variants;
    /// high bits in `self`/`hit`. Not reached: event delivery at the loop back edge (native code
    /// charges no cycles, so the 60 Hz fixture never makes an event due) and the vtable call
    /// unwinding.
    #[test]
    fn conveyor_v42_boundary() {
        const ENTRY: u32 = 0x0034_3130;
        const SELF: u32 = DATA + 0x2_0000;
        const HIT: u32 = DATA + 0x2_0400;
        const VT: u32 = DATA + 0x2_0800;
        const INST: u32 = DATA + 0x2_0c00;
        const MODEL: u32 = DATA + 0x2_1000;
        const BONES: u32 = DATA + 0x2_2000;
        const MATS: u32 = DATA + 0x2_3000;
        /// `fake_det`'s deterministic `v0` for call 0 targeting `fakes::FAKE`.
        const WORLD_MAT: u32 = DATA + 0x1_bda0;

        fakes::boundary(old_conveyor_v42, new_conveyor_v42, 160, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            for i in 0..5u32 {
                let next = if i == 0 || (seed + i) % 3 == 0 {
                    0xffff_ffffu32
                } else {
                    r.next_u32() % i
                };
                c.bus.write32(BONES + BONE_STRIDE * i, next);
                c.bus
                    .write32(BONES + BONE_STRIDE * i + BONE_MATRIX, MATS + 0x40 * i);
                for k in 0..16u32 {
                    c.bus.write32(
                        MATS + 0x40 * i + 4 * k,
                        float_word(&mut r, seed, i * 16 + k),
                    );
                }
            }
            for k in 0..16u32 {
                c.bus
                    .write32(WORLD_MAT + 4 * k, float_word(&mut r, seed, 0x100 + k));
            }
            for k in 0..4u32 {
                c.bus
                    .write32(AXIS_D + 4 * k, float_word(&mut r, seed, 0x140 + k));
            }
            c.bus.write32(SELF + NODE_VTABLE, VT);
            c.bus.write32(SELF + NODE_INSTANCE, INST);
            c.bus
                .write32(SELF + CONVEYOR_PUSH, float_word(&mut r, seed, 0x200));
            for k in 0..8u32 {
                c.bus.write8(
                    SELF + CONVEYOR_FLAGS + k,
                    if (seed + k) % 2 == 0 { 0 } else { 1 },
                );
            }
            let delta: i16 = match seed % 4 {
                0 => 0,
                1 => 4,
                2 => -4,
                _ => ((r.next_u32() as i16) & !3) as i16,
            };
            c.bus.write16(VT + VT_GET_WORLD, delta as u16);
            c.bus.write32(VT + VT_GET_WORLD_FN, fakes::FAKE);
            c.bus.write32(INST + INST_MODEL, MODEL);
            c.bus.write32(MODEL + MODEL_BONES, BONES);

            let index = if seed % 8 == 0 {
                0xffff_fff0u32 | (seed as u32 & 7)
            } else {
                (seed as u32 / 8) % 5
            };
            c.bus.write32(HIT + HIT_INDEX, index);
            for k in 0..16u32 {
                c.bus
                    .write32(HIT + 4 * k, float_word(&mut r, seed, 0x300 + k));
            }
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | HIT as u64;
            c.g[A3][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
        });
    }

    fn old_crowd_man3d_group_build_matrices(c: &mut Cpu) {
        ssx3_ee::s11::f_00344aa0__generated(c);
    }

    fn new_crowd_man3d_group_build_matrices(c: &mut Cpu) {
        a_crowd_man3d_group_build_matrices(c);
    }

    /// `CrowdMan3d_GroupBuildMatrices` branches reached: world lookup with a missing set, a
    /// missing ref high word, and a resolved instance (scale from `+0x84` vs address `0x84`);
    /// signed group count <= 0 (0 and -1) and 1..4 iterations; per entry flag == 0 / != 0 and
    /// parent == -1 / != -1 (all four combinations: direct copy or source copy plus in-place
    /// translation scaling, and parent-matrix multiply); mixed flagged/unflagged entries
    /// exercising the T2/T3 source offsets; high bits in `self` and in the `World_GetInstance`
    /// answer. Not reached: event delivery at the loop back edge (native code charges no cycles).
    #[test]
    fn crowd_man3d_group_build_matrices_boundary() {
        const ENTRY: u32 = 0x0034_4aa0;
        const THIS: u32 = DATA + 0x2_0000;
        const LIST: u32 = DATA + 0x2_1000;
        const OUT: u32 = DATA + 0x2_2000;
        const SRC: u32 = DATA + 0x2_3000;
        const ENTRY_MATS: u32 = DATA + 0x2_4000;
        const CELL: u32 = DATA + 0x2_5000;
        const WORLD: u32 = DATA + 0x2_5100;
        const SETS: u32 = DATA + 0x2_5200;
        const SET: u32 = DATA + 0x2_5300;
        const REFS: u32 = DATA + 0x2_5400;
        const INST: u32 = DATA + 0x2_6000;
        const GROUP: u32 = DATA + 0x2_7000;

        arm();
        fakes::boundary(
            old_crowd_man3d_group_build_matrices,
            new_crowd_man3d_group_build_matrices,
            180,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                c.bus
                    .write64(CFG_RET, high_bits(&mut r, seed) | CELL as u64);
                c.bus.write32(CELL, WORLD);
                c.bus.write32(WORLD + WORLD_SETS, SETS);

                let mode = seed % 5;
                let lo = r.next_u32() % 4;
                let hi = r.next_u32() % 4;
                for k in 0..4u32 {
                    let set = if mode != 0 && k == lo { SET } else { 0 };
                    c.bus.write32(SETS + 4 * k, set);
                    let word = if mode == 1 {
                        0x55u32
                    } else {
                        ((INST >> 2) << 8) | (r.next_u32() & 0xff)
                    };
                    c.bus.write32(REFS + 4 * k, word);
                }
                c.bus.write32(THIS + CROWD_ID, (hi << 8) | lo);
                c.bus.write32(SET + SET_REFS, REFS);
                c.bus
                    .write32(INST + INST_SCALE, float_word(&mut r, seed, 0x400));
                c.bus.write32(INST_SCALE, float_word(&mut r, seed, 0x401));

                c.bus.write32(THIS + CROWD_OUT, OUT);
                c.bus.write32(THIS + CROWD_SRC, SRC);
                c.bus.write32(THIS + CROWD_GROUP, GROUP);
                let count: i32 = match seed % 7 {
                    0 => 0,
                    1 => -1,
                    _ => 1 + (r.next_u32() % 4) as i32,
                };
                c.bus.write32(GROUP + GROUP_COUNT, count as u32);
                c.bus.write32(GROUP + GROUP_LIST, LIST);

                for k in 0..8 * 16u32 {
                    c.bus
                        .write32(OUT + 4 * k, float_word(&mut r, seed, 0x500 + k));
                }
                for k in 0..4 * 16u32 {
                    c.bus
                        .write32(ENTRY_MATS + 4 * k, float_word(&mut r, seed, 0x600 + k));
                }
                for item in 0..4u32 {
                    for k in 0..16u32 {
                        c.bus.write32(
                            SRC + SRC_STRIDE * item + SRC_MATRIX + 4 * k,
                            float_word(&mut r, seed, 0x700 + item * 16 + k),
                        );
                    }
                }
                for i in 0..4u32 {
                    let e = LIST + ENTRY_STRIDE * i;
                    let parent = if i == 0 || (seed + i) % 3 == 0 {
                        0xffff_ffffu32
                    } else {
                        r.next_u32() % i
                    };
                    c.bus.write32(e + ENTRY_PARENT, parent);
                    let flag = if (seed + 2 * i) % 2 == 0 {
                        0
                    } else {
                        r.next_u32() | 1
                    };
                    c.bus.write32(e + ENTRY_FLAG, flag);
                    c.bus.write32(e + ENTRY_MATRIX, ENTRY_MATS + OUT_STRIDE * i);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
                c.g[A1][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
                c.g[A3][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            },
        );
    }

    // --- Conveyor_Render. -----------------------------------------------------------------------
    // Branches: the state byte 0xff (visible), a table word != 6 (hidden), a table word 6 with the
    // record word != 3 (hidden) and == 3 (visible); the cull answer 1 (culled) and others (matrix
    // copy, UV scroll in the translation row, slot-96 draw with `a2 = 0`, `t0 = 2`). The view call
    // gets the hidden out pointer that the cull test receives in a3 (stack pointers compare
    // equal).

    const CR: u32 = DATA + 0x2b_a000;
    const CR_CULL: u32 = CR;
    const CR_SELF: u32 = CR + 0x100;
    const CR_INST: u32 = CR + 0x200;
    const CR_CELL: u32 = CR + 0x400;
    const CR_GFX: u32 = CR + 0x500;
    const CR_VT: u32 = CR + 0x600;
    const CR_TABLE: u32 = CR + 0x1000;
    const CR_CULL_FN: u32 = fakes::FAKE + 0x10;

    fn render_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == CR_CULL_FN && c.bus.read32(CR_CULL) == 1 {
            fakes::Map::AsWith(*r, 1)
        } else {
            fakes::Map::Keep
        }
    }

    #[test]
    fn conveyor_render_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s11::f_00343588__generated,
            a_conveyor_render,
            160,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0034_3588);
                let gp = crate::difftest::GAME_GP;
                c.bus.write32(gp + 0x16c8, CR_CELL);
                c.bus.write32(CR_CELL, CR_TABLE);
                c.bus.write32(gp + 0x2a90, CR_GFX);
                c.bus.write32(CR_GFX + 0x10d8, CR_VT);
                for (off, f) in [
                    (0x158u32, fakes::FAKE),
                    (0x2e8, CR_CULL_FN),
                    (0x300, fakes::FAKE + 0x20),
                ] {
                    let d = (r.next_u32() as i16 as i32 & !3) as u32;
                    c.bus.write16(CR_VT + off, d as u16);
                    c.bus.write32(CR_VT + off + 4, f);
                }
                for i in 0..0x40u32 / 4 {
                    c.bus.write32(CR_SELF + 4 * i, r.next_u32());
                }
                c.bus.write32(CR_SELF + NODE_INSTANCE, CR_INST);
                for i in 0..0x100u32 / 4 {
                    c.bus.write32(CR_INST + 4 * i, r.next_u32());
                }
                let state = match seed % 4 {
                    0 => 0xffu8,
                    n => n as u8 - 1,
                };
                let index = (seed / 4 % 5) as u16;
                c.bus.write8(CR_INST + 0x7d, state);
                c.bus.write16(CR_INST + 0x7e, index);
                let word = if seed / 20 % 3 == 1 { 5 } else { 6 };
                c.bus.write32(CR_TABLE + ((state as u32) << 3) + 0x24, word);
                c.bus.write32(
                    CR_TABLE + index as u32 * 0x18 + 0x3f0,
                    if seed / 7 % 3 == 0 { 2 } else { 3 },
                );
                c.bus.write32(CR_CULL, (seed / 3 % 2) as u32);
                c.g[A0][0] = high_bits(&mut r, seed) | CR_SELF as u64;
            },
            render_map,
            &[],
        );
    }
}
