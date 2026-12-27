//! `flexbridgenode_2` (object system), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-flexbridgenode-2`): the bridge node's force/intersection updates, the grid
//! rebuild and the flex-rail constructor.
//!
//! The bridge node, its segment array, points/normals, bounding box, matrix and the rail
//! descriptor stay in guest RAM at their real layout and are reached through the named offsets
//! below. Calls into code that is still register-level stay `call_full` calls by address with
//! whole 64-bit argument lanes (same-unit calls included), so the call logs match the generated
//! bodies'.
//!
//! Floats: `FlexBridge_ApplyForce` and `FlexBridge_UpdateIntersectInfo` reproduce the old VU0
//! `row_combine`/`vcross`/`vdot`/normalise arithmetic on [`VuF32`], and the scalar FPU operations
//! of `applyForce` on [`FpuF32`]. `FlexBridge_UpdateVerts` folds its `Math_SinCos` calls into the
//! same pure PS2 sin/cos core as `ssx3_math_sincos` (mirrored here because this crate does not
//! depend on `ssx3-game-util`), reproduces the old VU0 `vsqrt` length, `vmulx` scaling, vector
//! add/sub and normalisation, and leaves `f12` at the remainder `p` the old `Math_SinCos` leaf
//! left (the boundary oracle compares `f12`/`f13` at each guest call). Its `pos` point buffer and
//! old-box snapshot are typed-filled scratch buffers lent to one call each (accepted Rule 4
//! bridge); the old constructor's empty array-constructor loop (cycle charging only) is omitted.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the updateVerts scratch buffers), VU0/FPU register leftovers, event delivery timing in loop
//! back edges (the 60 Hz fixtures never make an event due), and stale argument registers for
//! callees that ignore them. Kernel services: none.

use crate::abi::arg64;
use crate::call::{JOB_RA, Unwound, VSlot, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. --------------------------------------------------

/// `World_GetNash()` (0x2d1be0).
const WORLD_GET_NASH: u32 = 0x002d_1be0;
/// `SpatialHash_Update(key, 0, id, box, old)` (0x3291e0).
const SPATIAL_HASH_UPDATE: u32 = 0x0032_91e0;
/// `WorldObj_ctor(self, type, a2, a3)` (0x34fb00).
const WORLD_OBJ_CTOR: u32 = 0x0034_fb00;
/// `operator new[]` (0x317e30).
const OPERATOR_NEW_ARRAY: u32 = 0x0031_7e30;
/// `EA_MemAllocNamed(size, name, flags, 0)` (0x317d70).
const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
/// `RailTube_ctor(memory, count * 8 - 9)` (0x372520).
const RAIL_TUBE_CTOR: u32 = 0x0037_2520;

// --- Guest layouts and constants. --------------------------------------------------------------

/// `cFlexBridgeNode` fields.
const NODE_VTABLE: u32 = 0x0c;
const NODE_ID: u32 = 0x18;
const NODE_END_VEC: u32 = 0x20;
const NODE_START_VEC: u32 = 0x30;
const NODE_COUNT: u32 = 0x50;
const NODE_FORCE_SCALE: u32 = 0x64;
const NODE_TORQUE_SCALE: u32 = 0x68;
const NODE_NODES: u32 = 0x74;
const NODE_MESH: u32 = 0x78;
const NODE_PTS: u32 = 0x7c;
const NODE_NORMS: u32 = 0x80;
const NODE_BOX_MIN: u32 = 0x90;
const NODE_BOX_MAX: u32 = 0xa0;

/// `sSpringNode` / grid segment fields (stride 0x50).
const SEG_SIZE: u32 = 0x50;
const SEG_POS: u32 = 0x00;
const SEG_ANGLE: u32 = 0x20;
const SEG_W: u32 = 0x24;
const SEG_A: u32 = 0x00;
const SEG_B: u32 = 0x10;
const SEG_F: u32 = 0x30;
const SEG_T: u32 = 0x40;

/// `tIntersectInfo` fields.
const INFO_POINT: u32 = 0x00;
const INFO_VEL: u32 = 0x20;
const INFO_ANGVEL: u32 = 0x30;
const INFO_FACE: u32 = 0x60;

/// The static X axis read by `updateIntersectInfo` and the static up vector of `updateVerts`.
const AXIS_X: u32 = 0x004f_f140;
const STATIC_UP: u32 = 0x004f_f160;
/// `.lit4` initial bounds (read from guest RAM at `gp - offset`).
const GP_BOUND_MIN: u32 = 0x2b3c;
const GP_BOUND_MAX: u32 = 0x2b38;

/// The vtable slot 24 (`getRootTransform`) at +0xc0 `{s16 delta; s16; u32 fn}`.
const VT_GET_ROOT_TRANSFORM: u32 = 24 * 8;
const MATRIX_ROW: u32 = 0x10;

/// The grid-mesh vtable slot 3 lives in the object at `mesh + 4`, slot offset 0x18.
const MESH_VTABLE: u32 = 0x04;
const MESH_SLOT_UPDATE: u32 = 3 * 8;

/// `cFlexRailNode` fields written by the constructor.
const RAIL_VTABLE: u32 = 0x0c;
const NODE_BOX_SIZE: u32 = 0x100;
const RAIL_COUNT: u32 = 0x20;
const RAIL_LEN: u32 = 0x24;
const RAIL_SEGS: u32 = 0x50;
const RAIL_TUBE: u32 = 0x58;
const RAIL_NODE_VTABLE: u32 = 0x0049_00d0;
const RAIL_SEG_BYTES: u32 = 0x40;
const RAIL_DESC_LINKS: u32 = 0x04;
const RAIL_DESC_LEN: u32 = 0x44;
const ALLOC_FLAGS: u64 = 0x2000_0000;
const RAIL_SEGS_TAG: u64 = 0x0048_e7c8;
const RAIL_TUBE_TAG: u64 = 0x004a_4008;
const RAIL_TUBE_SIZE: u64 = 0x0c;

/// The pure `Math_SinCos` core constants (same as `ssx3_game_util::math_sincos`).
const TWO_OVER_PI: FpuF32 = FpuF32(0x3f22_f983);
const HALF_PI: FpuF32 = FpuF32(0x3fc9_0fdb);
const SIN_POLY: [FpuF32; 4] = [
    FpuF32(0x3638_ef1f),
    FpuF32(0xb950_0d03),
    FpuF32(0x3c08_8889),
    FpuF32(0xbe2a_aaab),
];
const HALF: FpuF32 = FpuF32(0x3f00_0000);

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
}

/// A quadword (`lq`/`lqc2`, low four address bits ignored).
#[inline]
fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

/// A quadword store (`sq`/`sqc2`).
#[inline]
fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

#[inline]
fn rows_at(c: &mut Cpu, mat: u32) -> [V4; 4] {
    [
        rdq(c, mat),
        rdq(c, mat.wrapping_add(MATRIX_ROW)),
        rdq(c, mat.wrapping_add(2 * MATRIX_ROW)),
        rdq(c, mat.wrapping_add(3 * MATRIX_ROW)),
    ]
}

#[inline]
fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

#[inline]
fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

#[inline]
fn vscale(v: V4, s: VuF32) -> V4 {
    [v[0] * s, v[1] * s, v[2] * s, v[3] * s]
}

/// The old VU0 `mula`/`madda`/`madda`/`madd` matrix-times-vector sequence.
fn row_combine(rows: [V4; 4], v: V4) -> V4 {
    std::array::from_fn(|l| {
        let acc = rows[0][l] * v[0];
        let acc = VuF32::madd(acc, rows[1][l], v[1]);
        let acc = VuF32::madd(acc, rows[2][l], v[2]);
        VuF32::madd(acc, rows[3][l], v[3])
    })
}

/// The old VU0 cross product `a x b`, w lane zero (`opmula`/`opmsub` + `vsub.w`).
fn vcross(a: V4, b: V4) -> V4 {
    let acc = [a[1] * b[2], a[2] * b[0], a[0] * b[1]];
    [
        VuF32::msub(acc[0], b[1], a[2]),
        VuF32::msub(acc[1], b[2], a[0]),
        VuF32::msub(acc[2], b[0], a[1]),
        VuF32::ZERO,
    ]
}

/// The old four-lane VU0 dot product (`vaddw`/`vmul`/`vadday`/`vmaddaz`/`vmaddw`).
fn vdot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// The old four-lane VU0 sum-of-squares followed by `vsqrt`.
fn vlength(v: V4) -> VuF32 {
    let sq = [v[0] * v[0], v[1] * v[1], v[2] * v[2], v[3] * v[3]];
    let acc = sq[0] + sq[1];
    let acc = VuF32::madd(acc, VuF32::ONE, sq[2]);
    let sum = VuF32::madd(acc, VuF32::ONE, sq[3]);
    VuF32::sqrt(sum)
}

/// Normalise `v` with `vrsqrt Q, vf0.w, sum` and `vmulq.xyzw`.
fn vnormalize(v: V4) -> V4 {
    let sq = [v[0] * v[0], v[1] * v[1], v[2] * v[2], v[3] * v[3]];
    let acc = sq[0] + sq[1];
    let acc = VuF32::madd(acc, VuF32::ONE, sq[2]);
    let norm = VuF32::madd(acc, VuF32::ONE, sq[3]);
    let inv = VuF32::rsqrt(VuF32::ONE, norm);
    [v[0] * inv, v[1] * inv, v[2] * inv, v[3] * inv]
}

/// The pure `Math_SinCos` core, also returning the reduced remainder `p` the old leaf leaves
/// in `f12`.
fn quarter_turns(x: FpuF32) -> (i32, FpuF32) {
    let scaled = x * TWO_OVER_PI;
    let biased = if x.lt(FpuF32::ZERO) {
        scaled - HALF
    } else {
        scaled + HALF
    };
    let n = biased.to_i32();
    (n, x - FpuF32::from_i32(n) * HALF_PI)
}

fn horner3(s: FpuF32, k: &[FpuF32]) -> FpuF32 {
    (s * k[0] + k[1]) * s + k[2]
}

fn sin_cos_rem(rad: FpuF32) -> (FpuF32, FpuF32, FpuF32) {
    let (n, p) = quarter_turns(rad);
    let s = p * p;
    let factor = (horner3(s, &SIN_POLY) * s + SIN_POLY[3]) * s + FpuF32::ONE;
    let sin_p = factor * p;
    let cos_p = (FpuF32::ONE - sin_p * sin_p).sqrt();
    let (sin, cos) = match n & 3 {
        0 => (sin_p, cos_p),
        1 => (cos_p, -sin_p),
        2 => (-sin_p, -cos_p),
        _ => (-cos_p, sin_p),
    };
    (sin, cos, p)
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

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; restored when `f` returns normally.
fn with_frame<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let base = (old as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = old;
    }
    r
}

// --- cFlexBridgeNode::applyForce (0x346e38). ---------------------------------------------------

/// `void cFlexBridgeNode::applyForce(const tIntersectInfo&, const t4Vector&)` (0x346e38):
/// skip when the hit's face index is negative; get the root transform, transform the unit
/// bottom-right offset and the hit face normal, add the locally transformed force scaled by
/// `ForceScale` to the hit segment's `F`, and add the torque `TorqueScale * dot(n, force) *
/// dot(relPos, y)` to its `T`.
pub fn flex_bridge_apply_force(
    c: &mut Cpu,
    this_full: u64,
    info_full: u64,
    force_full: u64,
) -> R<()> {
    let this = this_full as u32;
    let info = info_full as u32;
    let force = force_full as u32;
    let face_wide = c.lw(info.wrapping_add(INFO_FACE)) as i64;
    if face_wide < 0 {
        return Ok(());
    }
    let vt = rd32(c, this.wrapping_add(NODE_VTABLE));
    let slot = VSlot::read(c, vt as u64, VT_GET_ROOT_TRANSFORM);
    let m = call_full(
        c,
        slot.func as u32,
        [slot.this(this_full), 0, 0, 0, 0, 0, 0, 0],
    )?;
    let m32 = m as u32;
    let rel_pos = vsub(
        rdq(c, info.wrapping_add(INFO_POINT)),
        rdq(c, m32.wrapping_add(3 * MATRIX_ROW)),
    );
    let bottom_right = rdq(c, this.wrapping_add(NODE_START_VEC));
    let y = row_combine(rows_at(c, m32), vnormalize(bottom_right));
    let face2 = c.lw(info.wrapping_add(INFO_FACE)) as u32;
    let norms = rd32(c, this.wrapping_add(NODE_NORMS));
    let nrm = rdq(c, norms.wrapping_add(face2.wrapping_shl(4)));
    let n = row_combine(rows_at(c, m32), nrm);
    let yoffset = vdot(rel_pos, y);
    let force_w_bits = c.bus.read32(force.wrapping_add(0x0c));
    let force_scale_bits = c.bus.read32(this.wrapping_add(NODE_FORCE_SCALE));
    let mpos = rdq(c, m32.wrapping_add(3 * MATRIX_ROW));
    let force_vec = [
        VuF32(c.bus.read32(force)),
        VuF32(c.bus.read32(force.wrapping_add(4))),
        VuF32(c.bus.read32(force.wrapping_add(8))),
        VuF32(c.bus.read32(force.wrapping_add(0x0c))),
    ];
    let f = vsub(force_vec, vscale(mpos, VuF32(force_w_bits)));
    // ToLocal: the old body does the three rows with scalar FPU multiply/add.
    let fx = FpuF32(f[0].0);
    let fy = FpuF32(f[1].0);
    let fz = FpuF32(f[2].0);
    let rx = {
        let m0 = FpuF32(c.bus.read32(m32));
        let m1 = FpuF32(c.bus.read32(m32.wrapping_add(4)));
        let m2 = FpuF32(c.bus.read32(m32.wrapping_add(8)));
        ((m0 * fx) + (m1 * fy)) + (m2 * fz)
    };
    let ry = {
        let m0 = FpuF32(c.bus.read32(m32.wrapping_add(0x10)));
        let m1 = FpuF32(c.bus.read32(m32.wrapping_add(0x14)));
        let m2 = FpuF32(c.bus.read32(m32.wrapping_add(0x18)));
        ((m0 * fx) + (m1 * fy)) + (m2 * fz)
    };
    let rz = {
        let m0 = FpuF32(c.bus.read32(m32.wrapping_add(0x20)));
        let m1 = FpuF32(c.bus.read32(m32.wrapping_add(0x24)));
        let m2 = FpuF32(c.bus.read32(m32.wrapping_add(0x28)));
        ((m0 * fx) + (m1 * fy)) + (m2 * fz)
    };
    let local = [VuF32(rx.0), VuF32(ry.0), VuF32(rz.0), VuF32(force_w_bits)];
    let force_scale = VuF32(force_scale_bits);
    let scaled = vscale(local, force_scale);
    let seg = (face_wide / 2) as u32;
    let nodes = rd32(c, this.wrapping_add(NODE_NODES));
    let node = nodes.wrapping_add(seg.wrapping_mul(SEG_SIZE));
    let f_old = rdq(c, node.wrapping_add(SEG_F));
    wrq(c, node.wrapping_add(SEG_F), vadd(f_old, scaled));
    // The force is read again from guest memory after the F store (it may alias F).
    let torque_scale = rdf(c, this.wrapping_add(NODE_TORQUE_SCALE));
    let dot_n_force = vdot(n, rdq(c, force));
    let t_old = rdf(c, node.wrapping_add(SEG_T));
    let torque = (torque_scale * FpuF32(dot_n_force.0)) * FpuF32(yoffset.0);
    c.sw(node.wrapping_add(SEG_T), (t_old + torque).0 as u64);
    Ok(())
}

// --- cFlexBridgeNode::updateIntersectInfo (0x3470d0). -----------------------------------------

/// `void cFlexBridgeNode::updateIntersectInfo(tIntersectInfo&)` (0x3470d0): for a nonnegative
/// face index, add the hit segment's point velocity and transformed scaled angular axis to
/// `intInfo`'s linear and angular velocity accumulators.
pub fn flex_bridge_update_intersect_info(c: &mut Cpu, this_full: u64, info_full: u64) -> R<()> {
    let this = this_full as u32;
    let info = info_full as u32;
    let face_wide = c.lw(info.wrapping_add(INFO_FACE)) as i64;
    if face_wide < 0 {
        return Ok(());
    }
    let vt = rd32(c, this.wrapping_add(NODE_VTABLE));
    let seg = (face_wide / 2) as u32;
    let nodes = rd32(c, this.wrapping_add(NODE_NODES));
    let slot = VSlot::read(c, vt as u64, VT_GET_ROOT_TRANSFORM);
    let m = call_full(
        c,
        slot.func as u32,
        [slot.this(this_full), 0, 0, 0, 0, 0, 0, 0],
    )?;
    let m32 = m as u32;
    let entry = nodes.wrapping_add(seg.wrapping_mul(SEG_SIZE));
    let w = VuF32(c.bus.read32(entry.wrapping_add(SEG_W)));
    let axis = vscale(rdq(c, AXIS_X), w);
    let r = row_combine(rows_at(c, m32), axis);
    let va = row_combine(rows_at(c, m32), rdq(c, entry.wrapping_add(SEG_A)));
    let arm = vsub(rdq(c, info.wrapping_add(INFO_POINT)), va);
    let vb = row_combine(rows_at(c, m32), rdq(c, entry.wrapping_add(SEG_B)));
    let cross = vcross(arm, r);
    let point_vel = vadd(vb, cross);
    let old_vel = rdq(c, info.wrapping_add(INFO_VEL));
    wrq(c, info.wrapping_add(INFO_VEL), vadd(old_vel, point_vel));
    let old_ang = rdq(c, info.wrapping_add(INFO_ANGVEL));
    wrq(c, info.wrapping_add(INFO_ANGVEL), vadd(old_ang, r));
    Ok(())
}

// --- FlexBridge_UpdateVerts (0x3475d8). -------------------------------------------------------

/// `void FlexBridge_UpdateVerts(cFlexBridgeNode* self)` (0x3475d8, `updateGrid`): rebuild the
/// two vertex rows from the segment positions and angles, compute and normalise the two face
/// normals of every quad, bound the transformed points and publish the box to the spatial hash
/// and the grid mesh.
pub fn flexbridge_update_verts(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let count_wide = c.lw(this.wrapping_add(NODE_COUNT));
    let count = count_wide as i64;
    let n32 = count_wide as u32;
    let nverts = (n32.wrapping_shl(1) as i32) as i64;
    let ntris = (n32.wrapping_sub(1).wrapping_shl(1) as i32) as i64;
    let pos_bytes = if nverts > 0 {
        (nverts as u32).wrapping_mul(12)
    } else {
        0
    };
    let pos_size = ((pos_bytes.max(1).wrapping_add(0x0f)) & !0x0f).max(0x10);
    let frame_size = pos_size.wrapping_add(0x20);
    with_frame(c, frame_size, |c, frame| -> R<()> {
        let oldbox = frame.wrapping_add(pos_size);

        // Lengths of the two end vectors scaled by the static up vector.
        let static_up = rdq(c, STATIC_UP);
        let sa = vscale(
            static_up,
            vlength(rdq(c, this.wrapping_add(NODE_START_VEC))),
        );
        let static_up = rdq(c, STATIC_UP);
        let sb = vscale(static_up, vlength(rdq(c, this.wrapping_add(NODE_END_VEC))));

        if count > 0 {
            let n16 = n32.wrapping_shl(4);
            let mut seg = rd32(c, this.wrapping_add(NODE_NODES));
            let mut second = n16;
            let mut i: u32 = 0;
            loop {
                let angle = FpuF32(c.bus.read32(seg.wrapping_add(SEG_ANGLE)));
                let (sin, cos, rem) = sin_cos_rem(angle);
                c.f[12] = rem.0;
                let sin = VuF32(sin.0);
                let cos = VuF32(cos.0);
                let pts1 = rd32(c, this.wrapping_add(NODE_PTS));
                let first_addr = pts1.wrapping_add(i.wrapping_shl(4));
                let start = rdq(c, this.wrapping_add(NODE_START_VEC));
                let pos = rdq(c, seg.wrapping_add(SEG_POS));
                let p1 = vadd(vadd(pos, vscale(start, cos)), vscale(sa, sin));
                wrq(c, first_addr, p1);
                let pts2 = rd32(c, this.wrapping_add(NODE_PTS));
                let second_addr = pts2.wrapping_add(second);
                let end = rdq(c, this.wrapping_add(NODE_END_VEC));
                let p2 = vsub(vadd(pos, vscale(end, cos)), vscale(sb, sin));
                wrq(c, second_addr, p2);
                i = i.wrapping_add(1);
                seg = seg.wrapping_add(SEG_SIZE);
                second = second.wrapping_add(0x10);
                let more = (i as i64) < count;
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x0034_76d8);
                }
            }
        }

        // Face normals: two per quad (k = 2v, ntris = 2 * (n - 1)).
        if ntris > 0 {
            let mut t1 = n32.wrapping_shl(4);
            let mut t2: u32 = 0;
            let mut t3: u32 = 0;
            loop {
                let pts1 = rd32(c, this.wrapping_add(NODE_PTS));
                let a1 = t3.wrapping_shl(4);
                let nrm1 = rd32(c, this.wrapping_add(NODE_NORMS));
                let a3 = t2.wrapping_shl(4);
                let v1 = a1.wrapping_add(pts1);
                t2 = t2.wrapping_add(2);
                let v0 = t1.wrapping_add(pts1);
                let nrm_first = a3.wrapping_add(nrm1);
                let sub1 = vsub(rdq(c, v0.wrapping_add(0x10)), rdq(c, v1));
                let pts2 = rd32(c, this.wrapping_add(NODE_PTS));
                let a0 = a1.wrapping_add(pts2);
                let v1b = t1.wrapping_add(pts2);
                let sub2 = vsub(rdq(c, v1b), rdq(c, a0));
                t3 = t3.wrapping_add(1);
                let more = (t2 as i64) < ntris;
                wrq(c, nrm_first, vnormalize(vcross(sub1, sub2)));

                let pts3 = rd32(c, this.wrapping_add(NODE_PTS));
                let nrm2 = rd32(c, this.wrapping_add(NODE_NORMS));
                let v0b = a1.wrapping_add(pts3);
                let nrm_second = a3.wrapping_add(nrm2);
                let sub3 = vsub(rdq(c, v0b.wrapping_add(0x10)), rdq(c, v0b));
                let pts4 = rd32(c, this.wrapping_add(NODE_PTS));
                let a1b = a1.wrapping_add(pts4);
                let v1c = t1.wrapping_add(pts4);
                let sub4 = vsub(rdq(c, v1c.wrapping_add(0x10)), rdq(c, a1b));
                t1 = t1.wrapping_add(0x10);
                wrq(
                    c,
                    nrm_second.wrapping_add(0x10),
                    vnormalize(vcross(sub3, sub4)),
                );
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x0034_7810);
                }
            }
        }

        // Bounds of the root-transformed vertices; the pos copy is the grid mesh input.
        let vt = rd32(c, this.wrapping_add(NODE_VTABLE));
        let slot = VSlot::read(c, vt as u64, VT_GET_ROOT_TRANSFORM);
        let gp = c.g[GP][0] as u32;
        let bound_min = FpuF32(c.bus.read32(gp.wrapping_sub(GP_BOUND_MIN)));
        let bound_max = FpuF32(c.bus.read32(gp.wrapping_sub(GP_BOUND_MAX)));
        let m = call_full(
            c,
            slot.func as u32,
            [slot.this(this_full), 0, 0, 0, 0, 0, 0, 0],
        )?;
        let m32 = m as u32;
        let mut min_x = bound_min;
        let mut min_y = bound_min;
        let mut min_z = bound_min;
        let mut max_x = bound_max;
        let mut max_y = bound_max;
        let mut max_z = bound_max;
        if nverts > 0 {
            let mut k: i64 = 0;
            let mut pos = frame;
            loop {
                let pts_ptr = rd32(c, this.wrapping_add(NODE_PTS));
                let addr = pts_ptr.wrapping_add((k as u32).wrapping_shl(4));
                let x_bits = c.bus.read32(addr);
                c.sw(pos, x_bits as u64);
                let y_bits = c.bus.read32(addr.wrapping_add(4));
                c.sw(pos.wrapping_add(4), y_bits as u64);
                let z_bits = c.bus.read32(addr.wrapping_add(8));
                c.sw(pos.wrapping_add(8), z_bits as u64);
                let trans = row_combine(rows_at(c, m32), rdq(c, addr));
                let tx = FpuF32(trans[0].0);
                let ty = FpuF32(trans[1].0);
                let tz = FpuF32(trans[2].0);
                if tx.lt(min_x) {
                    min_x = tx;
                }
                if max_x.lt(tx) {
                    max_x = tx;
                }
                if ty.lt(min_y) {
                    min_y = ty;
                }
                if max_y.lt(ty) {
                    max_y = ty;
                }
                if tz.lt(min_z) {
                    min_z = tz;
                }
                if max_z.lt(tz) {
                    max_z = tz;
                }
                k += 1;
                pos = pos.wrapping_add(0xc);
                if !(k < nverts) {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x0034_79b8);
                }
            }
        }
        let new_min = [
            VuF32(min_x.0),
            VuF32(min_y.0),
            VuF32(min_z.0),
            VuF32(FpuF32::ONE.0),
        ];
        let new_max = [
            VuF32(max_x.0),
            VuF32(max_y.0),
            VuF32(max_z.0),
            VuF32(FpuF32::ONE.0),
        ];
        let old_min = rdq(c, this.wrapping_add(NODE_BOX_MIN));
        let old_max = rdq(c, this.wrapping_add(NODE_BOX_MAX));
        wrq(c, oldbox, old_min);
        wrq(c, oldbox.wrapping_add(0x10), old_max);
        wrq(c, this.wrapping_add(NODE_BOX_MAX), new_max);
        let id_full = c.lw(this.wrapping_add(NODE_ID));
        wrq(c, this.wrapping_add(NODE_BOX_MIN), new_min);
        let nash = call_full(c, WORLD_GET_NASH, [0; 8])?;
        call_full(
            c,
            SPATIAL_HASH_UPDATE,
            [
                nash,
                0,
                id_full,
                sx(this.wrapping_add(NODE_BOX_MIN)),
                sx(oldbox),
                0,
                0,
                0,
            ],
        )?;
        let mesh = rd32(c, this.wrapping_add(NODE_MESH));
        let mesh_vt = rd32(c, mesh.wrapping_add(MESH_VTABLE));
        let delta = c.lh(mesh_vt.wrapping_add(MESH_SLOT_UPDATE));
        let target = rd32(c, mesh_vt.wrapping_add(MESH_SLOT_UPDATE + 4));
        let a0 = sx(mesh.wrapping_add(delta as u32));
        call_full(c, target, [a0, sx(frame), 0, 0, 0, 0, 0, 0])?;
        Ok(())
    })
}

// --- cFlexRailNode::cFlexRailNode (0x347d90). -------------------------------------------------

/// `cFlexRailNode* cFlexRailNode(self, type, a2, desc)` (0x347d90): call the base
/// `WorldObj_ctor(self, 1, type, a2)`, install the rail v-table, count the descriptor's links
/// that are not -1, allocate `count - 1` 0x40-byte segments into `self + 0x50`, and allocate and
/// initialise the tube `(0xc bytes, count*8 - 9)` into `self + 0x58`. Returns the whole incoming
/// `self`.
pub fn flex_rail_node_ctor(
    c: &mut Cpu,
    self_full: u64,
    type_full: u64,
    a2_full: u64,
    desc_full: u64,
) -> R<u64> {
    let this = self_full as u32;
    let desc = desc_full as u32;
    call_full(
        c,
        WORLD_OBJ_CTOR,
        [self_full, 1, type_full, a2_full, 0, 0, 0, 0],
    )?;
    c.sw(this.wrapping_add(RAIL_VTABLE), RAIL_NODE_VTABLE as u64);
    let len = c.lw(desc.wrapping_add(RAIL_DESC_LEN));
    c.sw(this.wrapping_add(RAIL_COUNT), 0);
    c.sw(this.wrapping_add(RAIL_LEN), len);
    let mut link = desc.wrapping_add(RAIL_DESC_LINKS);
    let mut i: i64 = 7;
    loop {
        let v = c.lw(link);
        let is_end = v == u64::MAX;
        i -= 1;
        if !is_end {
            let cur = c.lw(this.wrapping_add(RAIL_COUNT)) as u32;
            c.sw(this.wrapping_add(RAIL_COUNT), sx(cur.wrapping_add(1)));
        }
        let more = i >= 0;
        link = link.wrapping_add(4);
        if more {
            if event_due(c) {
                deliver_event_here(c, 0x0034_7de8);
            }
        } else {
            break;
        }
    }
    // The old body's array-constructor loop after `operator new[]` only charged cycles; the
    // segment array is allocated with `(count - 1) * 0x40` bytes.
    let count = c.lw(this.wrapping_add(RAIL_COUNT));
    let size = sx((count as u32).wrapping_sub(1).wrapping_shl(6));
    let segs = call_full(
        c,
        OPERATOR_NEW_ARRAY,
        [size, RAIL_SEGS_TAG, ALLOC_FLAGS, 0, 0, 0, 0, 0],
    )?;
    c.sw(this.wrapping_add(RAIL_SEGS), segs);
    let alloc = call_full(
        c,
        EA_MEM_ALLOC_NAMED,
        [RAIL_TUBE_SIZE, RAIL_TUBE_TAG, ALLOC_FLAGS, 0, 0, 0, 0, 0],
    )?;
    let count = c.lw(this.wrapping_add(RAIL_COUNT));
    let tube_arg = sx((count as u32).wrapping_shl(3).wrapping_sub(9));
    let tube = call_full(c, RAIL_TUBE_CTOR, [alloc, tube_arg, 0, 0, 0, 0, 0, 0])?;
    c.sw(this.wrapping_add(RAIL_TUBE), tube);
    let _ = NODE_BOX_SIZE;
    let _ = RAIL_SEG_BYTES;
    Ok(self_full)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_flex_bridge_apply_force(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = flex_bridge_apply_force(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_flex_bridge_update_intersect_info(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = flex_bridge_update_intersect_info(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_flexbridge_update_verts(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = flexbridge_update_verts(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_flex_rail_node_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = flex_rail_node_ctor(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0034_6e38,
        a_flex_bridge_apply_force,
        "FlexBridge_ApplyForce",
    ),
    (
        0x0034_70d0,
        a_flex_bridge_update_intersect_info,
        "FlexBridge_UpdateIntersectInfo",
    ),
    (
        0x0034_75d8,
        a_flexbridge_update_verts,
        "FlexBridge_UpdateVerts",
    ),
    (0x0034_7d90, a_flex_rail_node_ctor, "FlexRail_ctor"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row
    /// `flexbridgenode_2`).
    const GATE: u32 = DATA + 0x2bf0;
    const MAGIC: u32 = 0x5e22_0010;

    // This module's fixture range: DATA + 0x90000 .. 0x9f000.
    const FIX: u32 = DATA + 0x9_0000;
    const RESULT: u32 = FIX + 0x0000;
    const CFG: u32 = FIX + 0x0100;
    const JOURNAL: u32 = FIX + 0x0300;

    const NODE: u32 = FIX + 0x1000;
    const INFO: u32 = FIX + 0x1100;
    const FORCE: u32 = FIX + 0x1200;
    const VT: u32 = FIX + 0x1300;
    const MAT: u32 = FIX + 0x1400;
    const NORMS_APPLY: u32 = FIX + 0x1500;
    const NODES: u32 = FIX + 0x2000;
    const PTS: u32 = FIX + 0x3000;
    const NORMS_UPDATE: u32 = FIX + 0x3400;
    const MESH: u32 = FIX + 0x4000;
    const MESH_VT: u32 = FIX + 0x4100;
    const ROOT_VT: u32 = FIX + 0x4200;
    const RAIL_OBJ: u32 = FIX + 0x5000;
    const RAIL_DESC: u32 = FIX + 0x5200;

    // CFG words.
    const CFG_MATRIX_PTR: u32 = 0x00;
    const CFG_NASH_RET: u32 = 0x08;
    const CFG_NEW_ARRAY_RET: u32 = 0x10;
    const CFG_ALLOC_RET: u32 = 0x18;
    const CFG_TUBE_RET: u32 = 0x20;
    const CFG_NVERTS: u32 = 0x28;

    const GET_MATRIX: u32 = 0x0036_0970;
    const GRID_UPDATE: u32 = 0x0038_52e8;
    const SIN_COS: u32 = 0x0031_be50;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full64(r) & 0xffff_ffff_0000_0000,
        }
    }

    fn delta_for(seed: u32, r: &mut Rng) -> i16 {
        match seed % 6 {
            0 => 0,
            1 => 4,
            2 => -4,
            3 => 0x7ffc,
            4 => i16::MIN,
            _ => (r.next_u32() as i16) & !3,
        }
    }

    fn fill_floats(c: &mut Cpu, r: &mut Rng, at: u32, words: u32, mode: u32) {
        for i in 0..words {
            let v = match mode {
                0 => r.edge_f32(),
                1 => r.next_u32(),
                _ => r.f32(4.0),
            };
            c.bus.write32(at.wrapping_add(4 * i), v);
        }
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        for i in 0..0x100 / 4 {
            put32(c, CFG + 4 * i, 0);
        }
        for i in 0..0x200 / 4 {
            put32(c, JOURNAL + 4 * i, 0);
        }
        arm(c);
        r
    }

    // --- Gated fakes. -------------------------------------------------------------------------

    fn fake_get_matrix(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_matrix),
                ssx3_ee::s12::f_00360970__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_MATRIX_PTR);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_world_get_nash(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_world_get_nash),
                ssx3_ee::s09::f_002d1be0__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_NASH_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_spatial_hash_update(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_spatial_hash_update),
                ssx3_ee::s10::f_003291e0__generated,
            );
        }
        let nash = c.g[A0][0];
        let id = c.g[A2][0];
        let bbox = c.g[A3][0] as u32;
        let old = c.g[T0][0] as u32;
        put64(c, JOURNAL + 0x00, nash);
        put64(c, JOURNAL + 0x08, id);
        for i in 0..8u32 {
            let bv = c.bus.read32(bbox + 4 * i);
            put32(c, JOURNAL + 0x10 + 4 * i, bv);
            let ov = c.bus.read32(old + 4 * i);
            put32(c, JOURNAL + 0x30 + 4 * i, ov);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_grid_update(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_grid_update),
                ssx3_ee::s12::f_003852e8__generated,
            );
        }
        let ptr = c.g[A1][0] as u32;
        let nv = c.bus.read32(CFG + CFG_NVERTS) as i32;
        if nv > 0 {
            for k in 0..(nv as u32) * 3 {
                let v = c.bus.read32(ptr.wrapping_add(4 * k));
                put32(c, JOURNAL + 0x100 + 4 * k, v);
            }
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_world_obj_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_world_obj_ctor),
                ssx3_ee::s11::f_0034fb00__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_new_array(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_new_array),
                ssx3_ee::s10::f_00317e30__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_NEW_ARRAY_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_mem_alloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mem_alloc),
                ssx3_ee::s10::f_00317d70__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_ALLOC_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_tube_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_tube_ctor),
                ssx3_ee::s12::f_00372520__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_TUBE_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        use std::ptr::addr_of_mut;
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_00360970),
            fake_get_matrix,
            prev_cell(fake_get_matrix),
        );
        hook(
            addr_of_mut!(ssx3_ee::s09::OVERRIDE_002D1BE0),
            fake_world_get_nash,
            prev_cell(fake_world_get_nash),
        );
        hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_003291E0),
            fake_spatial_hash_update,
            prev_cell(fake_spatial_hash_update),
        );
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_003852E8),
            fake_grid_update,
            prev_cell(fake_grid_update),
        );
        hook(
            addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034FB00),
            fake_world_obj_ctor,
            prev_cell(fake_world_obj_ctor),
        );
        hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
            fake_new_array,
            prev_cell(fake_new_array),
        );
        hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317D70),
            fake_mem_alloc,
            prev_cell(fake_mem_alloc),
        );
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_00372520),
            fake_tube_ctor,
            prev_cell(fake_tube_ctor),
        );
        c.bus.write32(GATE, MAGIC);
    }

    // --- FlexBridge_ApplyForce. ---------------------------------------------------------------

    fn old_apply_force(c: &mut Cpu) {
        ssx3_ee::s11::f_00346e38__generated(c);
    }

    fn new_apply_force(c: &mut Cpu) {
        a_flex_bridge_apply_force(c);
    }

    // Branches: negative face index (no call, no write), zero/odd/large face indexes; whole
    // 64-bit returned matrix pointer with high bits; the slot-24 call with signed delta extremes;
    // a seed class with the force pointer aliasing the segment's F vector (the force is re-read
    // for the torque after F is stored). Edge/random floats cover the VU/FPU arithmetic.
    #[test]
    fn flex_bridge_apply_force_boundary() {
        fakes::boundary(old_apply_force, new_apply_force, 80, &|c, seed| {
            let mut r = prepare(c, seed, 0x0034_6e38);
            fill(c, &mut r, NODE, 0x100 / 4);
            fill(c, &mut r, INFO, 0x80 / 4);
            fill(c, &mut r, FORCE, 0x40 / 4);
            fill_floats(c, &mut r, NODES, 0x200 / 4, seed % 3);
            fill_floats(c, &mut r, NORMS_APPLY, 0x100 / 4, (seed / 2) % 3);
            fill_floats(c, &mut r, MAT, 0x40 / 4, (seed / 3) % 3);
            put32(c, NODE + NODE_VTABLE, VT);
            c.bus
                .write16(VT + VT_GET_ROOT_TRANSFORM, delta_for(seed, &mut r) as u16);
            put32(c, VT + VT_GET_ROOT_TRANSFORM + 4, GET_MATRIX);
            put32(c, NODE + NODE_NODES, NODES);
            put32(c, NODE + NODE_NORMS, NORMS_APPLY);
            put32(c, NODE + NODE_FORCE_SCALE, r.f32(2.0));
            put32(c, NODE + NODE_TORQUE_SCALE, r.f32(3.0));
            let face = match seed % 8 {
                0 => 0x8000_0000u32,
                1 => 0xffff_ffff,
                2 => 0,
                3 => 1,
                4 => 3,
                5 => 7,
                6 => r.next_u32() % 8,
                _ => 2,
            };
            put32(c, INFO + INFO_FACE, face);
            let mat_ptr = match seed % 4 {
                0 => MAT as u64,
                1 => 0x0000_0001_0000_0000u64 | MAT as u64,
                2 => 0x8000_0000_0000_0000u64 | MAT as u64,
                _ => (full64(&mut r) & 0xffff_ffff_0000_0000) | MAT as u64,
            };
            put64(c, CFG + CFG_MATRIX_PTR, mat_ptr);
            let force_ptr = if seed % 7 == 0 && face < 0x8000_0000 {
                let node = NODES.wrapping_add((face / 2).wrapping_mul(SEG_SIZE));
                node.wrapping_add(SEG_F)
            } else {
                FORCE
            };
            c.g[A0][0] = high_bits(&mut r, seed) | NODE as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | INFO as u64;
            c.g[A2][0] = high_bits(&mut r, seed / 3) | force_ptr as u64;
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- FlexBridge_UpdateIntersectInfo. ------------------------------------------------------

    fn old_update_intersect_info(c: &mut Cpu) {
        ssx3_ee::s11::f_003470d0__generated(c);
    }

    fn new_update_intersect_info(c: &mut Cpu) {
        a_flex_bridge_update_intersect_info(c);
    }

    // Branches: negative face index (no call, no writes) and zero/odd/even faces; the static X
    // axis, segment vectors and W, and the intInfo vectors are edge/random floats; the matrix
    // pointer carries high bits and the vtable slot has signed deltas.
    #[test]
    fn flex_bridge_update_intersect_info_boundary() {
        fakes::boundary(
            old_update_intersect_info,
            new_update_intersect_info,
            80,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0034_70d0);
                fill(c, &mut r, NODE, 0x100 / 4);
                fill(c, &mut r, INFO, 0x80 / 4);
                fill_floats(c, &mut r, NODES, 0x200 / 4, (seed / 2) % 3);
                fill_floats(c, &mut r, MAT, 0x40 / 4, (seed / 3) % 3);
                fill_floats(c, &mut r, AXIS_X, 4, seed % 3);
                put32(c, NODE + NODE_VTABLE, VT);
                c.bus
                    .write16(VT + VT_GET_ROOT_TRANSFORM, delta_for(seed, &mut r) as u16);
                put32(c, VT + VT_GET_ROOT_TRANSFORM + 4, GET_MATRIX);
                put32(c, NODE + NODE_NODES, NODES);
                let face = match seed % 6 {
                    0 => 0x8000_0000u32,
                    1 => 0xffff_ffff,
                    2 => 0,
                    3 => 1,
                    4 => 2,
                    _ => r.next_u32() % 8,
                };
                put32(c, INFO + INFO_FACE, face);
                let mat_ptr = match seed % 4 {
                    0 => MAT as u64,
                    1 => 0x0000_0001_0000_0000u64 | MAT as u64,
                    2 => 0x8000_0000_0000_0000u64 | MAT as u64,
                    _ => (full64(&mut r) & 0xffff_ffff_0000_0000) | MAT as u64,
                };
                put64(c, CFG + CFG_MATRIX_PTR, mat_ptr);
                c.g[A0][0] = high_bits(&mut r, seed) | NODE as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | INFO as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- FlexBridge_UpdateVerts. --------------------------------------------------------------

    fn old_update_verts(c: &mut Cpu) {
        ssx3_ee::s11::f_003475d8__generated(c);
    }

    fn new_update_verts(c: &mut Cpu) {
        a_flexbridge_update_verts(c);
    }

    fn drop_sin_cos(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == SIN_COS {
            fakes::Map::Drop(0)
        } else if r[0] as u32 == WORLD_GET_NASH {
            fakes::Map::As([r[0], 0, 0, 0, 0, 0, 0])
        } else if r[0] as u32 == SPATIAL_HASH_UPDATE {
            // Both boxes, including the one passed in t0, are journaled above.
            fakes::Map::As([r[0], r[1], r[2], r[3], r[4], 0, 0])
        } else if r[0] as u32 == GRID_UPDATE {
            fakes::Map::As([r[0], r[1], r[2], 0, 0, 0, 0])
        } else if r[0] as u32 == GET_MATRIX {
            // WorldObj_v24 takes just the adjusted receiver.
            fakes::Map::As([r[0], r[1], 0, 0, 0, 0, 0])
        } else {
            fakes::kernel_map(c, r)
        }
    }

    // Branches: count negative (all loops skipped), zero, one (node loop only), two through
    // four (node, normal and bound loops with several iterations), and a controlled count-3
    // seed with zero end vectors and an identity matrix whose points make both the "less than"
    // and "not less" sides of each of the six min/max comparisons execute. The old body's
    // Math_SinCos calls are dropped from the log; the typed body calls the pure core and leaves
    // the same reduced remainder in f12. The grid-mesh fake journals the pos buffer and the
    // spatial-hash fake journals both boxes and the forwarded 64-bit id/nash; loop events at
    // 0x3476d8/0x347810/0x3479b8 are not reached in the 60 Hz fixtures.
    #[test]
    fn flexbridge_update_verts_boundary() {
        fakes::boundary_mapped(
            old_update_verts,
            new_update_verts,
            120,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0034_75d8);
                fill(c, &mut r, NODE, 0x100 / 4);
                put32(c, NODE + NODE_VTABLE, ROOT_VT);
                c.bus.write16(
                    ROOT_VT + VT_GET_ROOT_TRANSFORM,
                    delta_for(seed, &mut r) as u16,
                );
                put32(c, ROOT_VT + VT_GET_ROOT_TRANSFORM + 4, GET_MATRIX);
                let controlled = seed % 8 == 0;
                let count: i32 = if controlled {
                    3
                } else {
                    match seed % 7 {
                        0 => -1,
                        1 => 0,
                        2 => 1,
                        3 => 2,
                        4 => 3,
                        5 => 4,
                        _ => 2,
                    }
                };
                put32(c, NODE + NODE_COUNT, count as u32);
                put32(c, NODE + NODE_NODES, NODES);
                put32(c, NODE + NODE_MESH, MESH);
                put32(c, NODE + NODE_PTS, PTS);
                put32(c, NODE + NODE_NORMS, NORMS_UPDATE);
                let id = if seed % 2 == 0 {
                    0x8000_0000u32 | (r.next_u32() & 0x7fff_ffff)
                } else {
                    r.next_u32() & 0x7fff_ffff
                };
                put32(c, NODE + NODE_ID, id);
                put32(c, MESH + MESH_VTABLE, MESH_VT);
                c.bus.write16(
                    MESH_VT + MESH_SLOT_UPDATE,
                    delta_for(seed / 3, &mut r) as u16,
                );
                put32(c, MESH_VT + MESH_SLOT_UPDATE + 4, GRID_UPDATE);
                if controlled {
                    for seg_i in 0..3u32 {
                        let seg = NODES.wrapping_add(seg_i.wrapping_mul(SEG_SIZE));
                        let vals: [[f32; 4]; 3] = [
                            [-2.0, -1.0, -3.0, 1.0],
                            [5.0, -4.0, 2.0, 1.0],
                            [1.0, 3.0, -1.0, 1.0],
                        ];
                        for lane in 0..4u32 {
                            put32(
                                c,
                                seg + 4 * lane,
                                vals[seg_i as usize][lane as usize].to_bits(),
                            );
                        }
                        put32(
                            c,
                            seg + SEG_ANGLE,
                            [0.5f32, 1.0, 1.5][seg_i as usize].to_bits(),
                        );
                    }
                    for lane in 0..4u32 {
                        put32(c, NODE + NODE_END_VEC + 4 * lane, 0);
                        put32(c, NODE + NODE_START_VEC + 4 * lane, 0);
                    }
                    let ident = [
                        0x3f80_0000u32,
                        0,
                        0,
                        0,
                        0,
                        0x3f80_0000,
                        0,
                        0,
                        0,
                        0,
                        0x3f80_0000,
                        0,
                        0,
                        0,
                        0,
                        0x3f80_0000,
                    ];
                    for (i, w) in ident.iter().enumerate() {
                        put32(c, MAT + 4 * i as u32, *w);
                    }
                } else {
                    fill_floats(c, &mut r, NODES, 0x200 / 4, seed % 3);
                    fill_floats(c, &mut r, MAT, 0x40 / 4, (seed / 3) % 3);
                }
                fill_floats(c, &mut r, STATIC_UP, 4, (seed / 2) % 3);
                fill_floats(c, &mut r, PTS, 0x200 / 4, (seed / 3) % 3);
                fill_floats(c, &mut r, NORMS_UPDATE, 0x200 / 4, (seed / 3) % 3);
                let mat_ptr = match seed % 4 {
                    0 => MAT as u64,
                    1 => 0x0000_0001_0000_0000u64 | MAT as u64,
                    2 => 0x8000_0000_0000_0000u64 | MAT as u64,
                    _ => (full64(&mut r) & 0xffff_ffff_0000_0000) | MAT as u64,
                };
                put64(c, CFG + CFG_MATRIX_PTR, mat_ptr);
                let nash = match seed % 4 {
                    0 => 0,
                    1 => 0x0000_0001_0000_0000u64,
                    2 => full64(&mut r),
                    _ => 0x8000_0000_0000_0001u64,
                };
                put64(c, CFG + CFG_NASH_RET, nash);
                put32(c, CFG + CFG_NVERTS, (count.max(0) * 2) as u32);
                put32(c, GAME_GP - 0x2ec0, 0x3f22_f983);
                put32(c, GAME_GP - 0x2ebc, 0x3fc9_0fdb);
                put32(c, GAME_GP - 0x2eb8, 0x3638_ef1f);
                put32(c, GAME_GP - 0x2eb4, 0xb950_0d03);
                put32(c, GAME_GP - 0x2eb0, 0x3c08_8889);
                put32(c, GAME_GP - 0x2eac, 0xbe2a_aaab);
                put32(c, GAME_GP - GP_BOUND_MIN, 10_000_000_000.0f32.to_bits());
                put32(c, GAME_GP - GP_BOUND_MAX, (-10_000_000_000.0f32).to_bits());
                c.g[A0][0] = high_bits(&mut r, seed) | NODE as u64;
            },
            drop_sin_cos,
            &[],
        );
    }

    // --- FlexRail_ctor. -----------------------------------------------------------------------

    fn old_rail_ctor(c: &mut Cpu) {
        ssx3_ee::s11::f_00347d90__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_rail_ctor(c: &mut Cpu) {
        a_flex_rail_node_ctor(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    // Branches: the eight descriptor links each -1 or not (link 0 never -1, so the counted
    // links range 1..8), length random, all four incoming lanes carrying arbitrary high bits
    // (forwarded whole to `WorldObj_ctor`), allocation returns with high bits (low word stored,
    // allocation pointer forwarded whole to `RailTube_ctor`), and the returned whole `self`.
    #[test]
    fn flex_rail_node_ctor_boundary() {
        fakes::boundary(old_rail_ctor, new_rail_ctor, 80, &|c, seed| {
            let mut r = prepare(c, seed, 0x0034_7d90);
            fill(c, &mut r, RAIL_OBJ, 0x100 / 4);
            fill(c, &mut r, RAIL_DESC, 0x60 / 4);
            put32(c, RAIL_DESC + RAIL_DESC_LINKS, r.next_u32() & 0x7fff_ffff);
            for i in 1..8u32 {
                let v = if (seed >> i) & 1 == 1 {
                    0xffff_ffff
                } else {
                    r.next_u32()
                };
                put32(c, RAIL_DESC + RAIL_DESC_LINKS + 4 * i, v);
            }
            put32(c, RAIL_DESC + RAIL_DESC_LEN, r.next_u32());
            put64(
                c,
                CFG + CFG_NEW_ARRAY_RET,
                match seed % 3 {
                    0 => full64(&mut r),
                    1 => 0xffff_ffff_8000_2000,
                    _ => (RAIL_OBJ + 0x800) as u64,
                },
            );
            put64(
                c,
                CFG + CFG_ALLOC_RET,
                match seed % 3 {
                    0 => full64(&mut r),
                    1 => 0x0000_0001_1234_5678,
                    _ => (RAIL_OBJ + 0x900) as u64,
                },
            );
            put64(
                c,
                CFG + CFG_TUBE_RET,
                match seed % 3 {
                    0 => full64(&mut r),
                    1 => 0xffff_ffff_8000_3000,
                    _ => (RAIL_OBJ + 0xa00) as u64,
                },
            );
            c.g[A0][0] = high_bits(&mut r, seed) | RAIL_OBJ as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = high_bits(&mut r, seed / 2) | RAIL_DESC as u64;
        });
    }
}
