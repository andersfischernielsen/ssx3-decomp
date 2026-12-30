//! `src/ai/rider.cpp`, native (cluster n7, list `list-n7-ai-rider-8`): `Rider_SolveLegIK`,
//! `Rider_UpdateBoardLean`, `Rider_GetMainStateName` and `cRider_getMass`.
//!
//! The rider is the typed `Rider` (`read_rider`, `with_rider`). Its model (bone offsets, bone
//! transforms `{pos, quat}`, scale) and the transforms the functions fill stay in guest RAM at
//! their layout, through the named offsets below; the leg index triple and the pose `xf` are the
//! rider's own `right_leg`/`left_leg` and position/rotation when the caller passes them (a
//! pointer anywhere else is read raw). Everything the old bodies parked on their stacks (the scaled bone
//! vectors, the intermediate quaternions and positions) is Rust values; the only guest memory
//! left is what a register-level callee fills (`Math_SinCos`'s two floats, lent per call through
//! `scratch::lend` and read into Rust right after); `Quat_Slerp` is its value core
//! (`quat_slerp_value`, the foot's rotation read typed). Callees that are still
//! register-level are `gcall`s by address with the argument registers the old bodies set; the
//! floats they read (`f12`) are set where the old bodies set them.
//!
//! Floats: the FPU arithmetic (bone length products, the knee cosine, the dead zones, the angle
//! scaling, the mass) goes through [`FpuF32`] and the VU0 macro code (vector add, subtract and
//! scale by a register, the four-lane dot product, `rsqrt`, `sqrt` and `div` into Q, the outer
//! product, the quaternion product and the vector rotation) through [`VuF32`], lane by lane in the
//! old instruction order. All four lanes of every vector take part, as the old `xyzw` operations
//! did.
//!
//! Not reproduced on purpose: cycle charges, event delivery, the old frames' callee-saved
//! register and FPR saves, VU0 register/accumulator/Q leftovers, FCC leftovers, the dead stack
//! stores of the scaled bone vectors, and the argument registers the old bodies left stale for
//! callees that do not read them. Kernel services: none.

use crate::abi::{arg, farg, set_fret, set_ret};
use crate::call::{Unwound, gcall};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_animation::animmodel::{BoneRecord, local_pose_entry, set_skel_bone, skel_bone};
use ssx3_game_base::anim_model::read_model;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::rider::LegInfo;
use ssx3_game_base::race::{read_rider, with_rider};
use ssx3_game_base::scratch::lend;
use ssx3_game_bx::ps2main::quat_slerp_value;

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w), as stored in a quadword.
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

/// `Quat_Slerp(Quat* out, const Quat* from, const Quat* to)`, the blend in `f12`: called through
/// its value core; the tests drop the old body's call.
#[cfg(test)]
const QUAT_SLERP: u32 = 0x0031_bcb0;
/// `Math_SinCos(float angle, float* sin, float* cos)`, the angle in `f12`.
const MATH_SIN_COS: u32 = 0x0031_be50;
/// `float Math_Asin(float)` (`f12` in, `f0` out).
const MATH_ASIN: u32 = 0x0031_c128;
/// `BELibrary* BELibrary_GetInstance()`.
const BE_GET_INSTANCE: u32 = 0x0014_dc80;
/// `void* BELibrary_GetInterface(BELibrary*, int which)`.
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
/// `int BE_GetRiderCharDBWeight(iface, rider_index)`.
const BE_GET_WEIGHT: u32 = 0x0014_ef30;
/// `float BECharInt_GetAttrib5Factor(iface, rider_index, kind)` (`f0`).
const BE_GET_ATTRIB: u32 = 0x0014_8f50;

// --- Guest data and struct offsets. ------------------------------------------------------------

/// The rider's model (`anim_model`): its bone offset table (`+0x24`, 16 bytes a bone), the bone
/// transform array (`+0x2c`, 32 bytes a bone: position quadword, orientation quaternion at
/// `+0x10`); the scale vector is read typed.
const MODEL_BONE_OFFSETS: u32 = 0x24;
/// The orientation quaternion of a transform.
const XF_QUAT: u32 = 0x10;
/// Where the legs and the pose (`position`, `rotation`) sit in the rider.
const R_RIGHT_LEG: u32 = 0x8e0;
const R_LEFT_LEG: u32 = 0x910;
const R_POSE: u32 = 0x110;

/// Global vectors (`.bss`, set up at boot): the bone pivot subtracted before rotating a bone
/// offset, and the rotation axes.
const PIVOT: u32 = 0x004f_f130;
const AXIS_X: u32 = 0x004f_f140;
const AXIS_Z: u32 = 0x004f_f150;
const AXIS_Y: u32 = 0x004f_f160;

/// `.lit4` words (`gp - off`): the knee angle's quarter turn, the epsilon of the swing axis, the
/// roll and pitch factors of the lean, the spin factor, and the toughness factor of the mass.
const LIT_QUARTER_TURN: u32 = 0x7978;
const LIT_SWING_EPS: u32 = 0x7974;
const LIT_LEAN_ROLL: u32 = 0x7970;
const LIT_LEAN_PITCH: u32 = 0x796c;
const LIT_LEAN_SPIN: u32 = 0x7968;
const LIT_TOUGHNESS: u32 = 0x7964;

const HALF: FpuF32 = FpuF32(0x3f00_0000);
const MINUS_ONE: VuF32 = VuF32(0xbf80_0000);
/// The weight of the body offset by the pitch input (45.0) and the mass scale step (10.0).
const PITCH_BODY: FpuF32 = FpuF32(0x4234_0000);
const MASS_SCALE_STEP: FpuF32 = FpuF32(0x4120_0000);
/// `BELibrary_GetInterface` kinds: the character weights and the collision attributes.
const IFACE_WEIGHT: u32 = 2;
const IFACE_COLLISION: u32 = 3;

// --- Helpers. ----------------------------------------------------------------------------------

/// Bone `bone`'s local position (the model's bone offset, four raw words); a pointer in no live
/// block or a bone past the block halts.
fn bone_offset(c: &mut Cpu, model: u32, bone: u32) -> [u32; 4] {
    match local_pose_entry(c, model, MODEL_BONE_OFFSETS, bone) {
        Some(e) => e,
        None => {
            (c.hooks.fatal)(
                c,
                SOLVE_LEG_IK_ENTRY,
                "Rider_SolveLegIK/UpdateBoardLean: bone offset array missing or bone past its block",
            );
            [0; 4]
        }
    }
}

const SOLVE_LEG_IK_ENTRY: u32 = 0x0011_f3d8;

/// Bone `bone`'s record of the model's typed skeleton; a pointer in no live block or a bone past
/// the block halts.
fn bone_rec(c: &mut Cpu, model: u32, bone: u32) -> BoneRecord {
    match skel_bone(c, model, bone) {
        Some(e) => e,
        None => {
            (c.hooks.fatal)(
                c,
                SOLVE_LEG_IK_ENTRY,
                "Rider_SolveLegIK: skeleton array missing or bone past its block",
            );
            [0; 8]
        }
    }
}

fn set_bone_rec(c: &mut Cpu, model: u32, bone: u32, rec: BoneRecord) {
    if !set_skel_bone(c, model, bone, rec) {
        (c.hooks.fatal)(
            c,
            SOLVE_LEG_IK_ENTRY,
            "Rider_SolveLegIK: skeleton array missing or bone past its block",
        );
    }
}

fn words_v4(w: &[u32]) -> V4 {
    [VuF32(w[0]), VuF32(w[1]), VuF32(w[2]), VuF32(w[3])]
}

/// Bone `bone`'s position (words 0..4).
fn bone_pos(c: &mut Cpu, model: u32, bone: u32) -> V4 {
    words_v4(&bone_rec(c, model, bone)[..4])
}

/// Bone `bone`'s rotation quaternion (words 4..8).
fn bone_quat(c: &mut Cpu, model: u32, bone: u32) -> V4 {
    words_v4(&bone_rec(c, model, bone)[4..])
}

fn set_bone_pos(c: &mut Cpu, model: u32, bone: u32, v: V4) {
    let mut rec = bone_rec(c, model, bone);
    rec[..4].copy_from_slice(&v.map(|l| l.0));
    set_bone_rec(c, model, bone, rec);
}

fn set_bone_quat(c: &mut Cpu, model: u32, bone: u32, v: V4) {
    let mut rec = bone_rec(c, model, bone);
    rec[4..].copy_from_slice(&v.map(|l| l.0));
    set_bone_rec(c, model, bone, rec);
}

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

/// A VU result as an FPU value (the bits move through `qmfc2`/`mtc1`) and back.
fn fp(v: VuF32) -> FpuF32 {
    FpuF32(v.0)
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

/// A typed rider vector as VU lanes, and back.
fn quad(v: [f32; 4]) -> V4 {
    v.map(VuF32::from_f32)
}

fn unquad(v: V4) -> [f32; 4] {
    v.map(VuF32::to_f32)
}

/// The hip, knee and foot bone indices of the leg descriptor `leg` (the rider's own legs, else
/// raw words).
fn leg_bones(c: &mut Cpu, r: u32, leg: u32) -> (u32, u32, u32) {
    let bones = |l: &LegInfo| (l.thigh_skel_index, l.calf_skel_index, l.foot_skel_index);
    let (h, k, f) = if leg == r.wrapping_add(R_RIGHT_LEG) {
        read_rider(c, r, |x| bones(&x.right_leg))
    } else if leg == r.wrapping_add(R_LEFT_LEG) {
        read_rider(c, r, |x| bones(&x.left_leg))
    } else {
        let w = |c: &mut Cpu, o: u32| c.lw(leg.wrapping_add(o)) as i32;
        (w(c, 0), w(c, 4), w(c, 8))
    };
    (h as u32, k as u32, f as u32)
}

/// The pose `xf` (`{position, quaternion}`): the rider's own position and rotation when `xf` is
/// them, else raw.
fn pose_pos(c: &mut Cpu, r: u32, xf: u32) -> V4 {
    if xf == r.wrapping_add(R_POSE) {
        quad(read_rider(c, r, |x| x.position))
    } else {
        rdq(c, xf)
    }
}

fn pose_quat(c: &mut Cpu, r: u32, xf: u32) -> V4 {
    if xf == r.wrapping_add(R_POSE) {
        quad(read_rider(c, r, |x| x.rotation))
    } else {
        rdq(c, xf + XF_QUAT)
    }
}

fn set_pose_pos(c: &mut Cpu, r: u32, xf: u32, v: V4) {
    if xf == r.wrapping_add(R_POSE) {
        with_rider(c, r, |x| x.position = unquad(v));
    } else {
        wrq(c, xf, v);
    }
}

fn set_pose_quat(c: &mut Cpu, r: u32, xf: u32, v: V4) {
    if xf == r.wrapping_add(R_POSE) {
        with_rider(c, r, |x| x.rotation = unquad(v));
    } else {
        wrq(c, xf + XF_QUAT, v);
    }
}

fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

/// `vmulx.xyzw`: every lane times a scalar (the scalar's bits come from a GPR).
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

/// `vrsqrt Q, vf0w, dot` and `vmulq`: the vector times `1 / sqrt(dot(a, a))`.
fn vnormalize(a: V4) -> V4 {
    let q = VuF32::rsqrt(VuF32::ONE, vdot(a, a));
    vscale(a, q)
}

/// `OPMULA` + `OPMSUB` (and `w = w - w` = 0): the cross product `a x b`.
fn cross(a: V4, b: V4) -> V4 {
    [
        VuF32::msub(a[1] * b[2], b[1], a[2]),
        VuF32::msub(a[2] * b[0], b[2], a[0]),
        VuF32::msub(a[0] * b[1], b[0], a[1]),
        VuF32::ZERO,
    ]
}

/// The vector `v` rotated by the quaternion `q`: `v * 1 + c1 * q.w + c1 * q.w + c2 * 1 + c2 * 1`
/// with `c1 = q x v` and `c2 = q x c1` (`MULA`, two `MADDA` by `q.w`, `MADDA` and `MADD` by
/// `vf0.w`); `w` is `w - w` = 0.
fn rotate(q: V4, v: V4) -> V4 {
    let c1 = cross(q, v);
    let c2 = cross(q, c1);
    let mut out = [VuF32::ZERO; 4];
    for i in 0..3 {
        let mut acc = v[i] * VuF32::ONE;
        acc = VuF32::madd(acc, c1[i], q[3]);
        acc = VuF32::madd(acc, c1[i], q[3]);
        acc = VuF32::madd(acc, c2[i], VuF32::ONE);
        out[i] = VuF32::madd(acc, c2[i], VuF32::ONE);
    }
    out
}

/// The quaternion product `a * b` as the old code computes it: `xyz = a.xyz * b.w + b.xyz * a.w
/// + a x b`, `w = a.w b.w - a.x b.x - a.y b.y - a.z b.z`.
fn qmul(a: V4, b: V4) -> V4 {
    let cr = cross(a, b);
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let mut out = [VuF32::ZERO; 4];
    for i in 0..3 {
        let acc = VuF32::madd(a[i] * b[3], b[i], a[3]);
        out[i] = VuF32::madd(acc, cr[i], VuF32::ONE);
    }
    let acc = p[3] - p[0];
    let acc = VuF32::msub(acc, VuF32::ONE, p[1]);
    out[3] = VuF32::msub(acc, VuF32::ONE, p[2]);
    out
}

/// The quaternion `{axis * sin, cos}` from the three words of a global axis (`FpuF32` products,
/// as the old body's `mul.s`).
fn axis_quat(c: &mut Cpu, axis: u32, sin: FpuF32, cos: FpuF32) -> V4 {
    let ax = rdf(c, axis);
    let ay = rdf(c, axis + 4);
    let az = rdf(c, axis + 8);
    [vu(sin * ax), vu(sin * ay), vu(sin * az), vu(cos)]
}

/// `Math_SinCos(angle)` into a lent pair: the sine and the cosine.
fn sin_cos(c: &mut Cpu, angle: FpuF32) -> R<(FpuF32, FpuF32)> {
    c.f[12] = angle.0;
    lend(c, 0x10, |c, at| {
        gcall(c, MATH_SIN_COS, [at, at + 4])?;
        Ok((rdf(c, at), rdf(c, at + 4)))
    })
}

/// `Math_Asin(value)`: the result (`f0`).
fn asin(c: &mut Cpu, value: FpuF32) -> R<FpuF32> {
    c.f[12] = value.0;
    gcall(c, MATH_ASIN, [0u32; 0])?;
    Ok(FpuF32(c.f[0]))
}

/// Finish a function that made calls: the caller's return address back (nothing if a callee
/// unwound).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// As [`done_void`], with a word result in `v0`.
fn done_word(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// As [`done_void`], with a float result in `f0`.
fn done_float(c: &mut Cpu, ra: u64, r: R<FpuF32>) {
    if let Ok(v) = r {
        set_fret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- Rider_SolveLegIK. ---------------------------------------------------------------------------

/// `void Rider_SolveLegIK(Rider* r, const int bones[3], const Xform* target, float blend)`
/// (0x11f3d8): `bones` = {hip, knee, foot}. The foot transform moves to the target (`blend ==
/// 1`) or towards it (position lerp, `Quat_Slerp`'s value core for the orientation); the knee
/// angle follows
/// from the two bone lengths (the x of the scaled bone offsets) and the hip-foot distance (the
/// cosine, clamped to [-1, 1], through `Math_Asin`); the hip is swung about `knee x foot` so that
/// the leg reaches the foot (when the axis is longer than the epsilon); the knee transform is
/// written last, hanging off the hip.
pub fn rider_solve_leg_ik(c: &mut Cpu, r: u32, leg: u32, target: u32, blend: FpuF32) -> R<()> {
    solve_leg_ik(c, r, leg, target, blend)
}

fn solve_leg_ik(c: &mut Cpu, r: u32, leg: u32, target: u32, blend: FpuF32) -> R<()> {
    // The foot: onto the target, or towards it.
    let full = blend.eq_s(FpuF32::ONE);
    let model = read_rider(c, r, |x| x.anim_model);
    let (hip_index, knee_index, foot_index) = leg_bones(c, r, leg);
    if full {
        let pos = rdq(c, target);
        let quat = rdq(c, target.wrapping_add(XF_QUAT));
        set_bone_pos(c, model, foot_index, pos);
        set_bone_quat(c, model, foot_index, quat);
    } else {
        // foot.pos += (target.pos - foot.pos) * blend
        let delta = vsub(rdq(c, target), bone_pos(c, model, foot_index));
        let step = vscale(delta, vu(blend));
        let moved = vadd(bone_pos(c, model, foot_index), step);
        set_bone_pos(c, model, foot_index, moved);
        // foot.rot = slerp(foot.rot, target.rot, blend): the foot read typed, the target's four
        // words (no quad alignment), by value; `f12` holds the blend as the old call left it.
        c.f[12] = blend.0;
        let to = [0, 4, 8, 0xc].map(|o| VuF32(rd32(c, target.wrapping_add(XF_QUAT + o))));
        let from = bone_quat(c, model, foot_index);
        let slerped = quat_slerp_value(c, from, to, blend)?;
        set_bone_quat(c, model, foot_index, slerped);
    }

    // Bone lengths: the x of the scaled offsets of the knee and foot bones.
    let model = read_rider(c, r, |x| x.anim_model);
    let scale_x = FpuF32::from_f32(read_model(c, model, |m| m.scale[0]));
    let upper = FpuF32(bone_offset(c, model, knee_index)[0]) * scale_x;
    let upper2 = upper * upper;
    let scale_x = FpuF32::from_f32(read_model(c, model, |m| m.scale[0]));
    let lower = FpuF32(bone_offset(c, model, foot_index)[0]) * scale_x;
    let lower2 = lower * lower;
    let toward_foot = vsub(
        bone_pos(c, model, foot_index),
        bone_pos(c, model, hip_index),
    );
    let product = upper * lower;

    // The cosine of the knee by the law of cosines, clamped.
    let dist2 = fp(vdot(toward_foot, toward_foot));
    let t = dist2 - upper2;
    let t = t - lower2;
    let t = t * HALF;
    let cos = t.div(product);
    let minus_one = fp(MINUS_ONE);
    let clamped = if minus_one.le(cos) {
        cos.min(FpuF32::ONE)
    } else {
        minus_one
    };

    // The knee: rotate about AXIS_Y by asin(cos) - pi/2.
    let angle = asin(c, clamped)?;
    let quarter = lit(c, LIT_QUARTER_TURN);
    let angle = angle - quarter;
    let knee_local = [vu(upper), VuF32::ZERO, VuF32::ZERO, VuF32::ONE];
    let (sin, cos) = sin_cos(c, angle * HALF)?;
    let knee_quat = axis_quat(c, AXIS_Y, sin, cos);
    let eps = lit(c, LIT_SWING_EPS);

    // Where the knee and the foot end up from the (unswung) hip.
    let hip_quat = bone_quat(c, model, hip_index);
    let hip_knee = qmul(hip_quat, knee_quat);
    let pivot = rdq(c, PIVOT);
    let off = vsub(knee_local, pivot);
    let rot = rotate(hip_quat, off);
    let hip_pos = bone_pos(c, model, hip_index);
    let knee_pos = vadd(rot, hip_pos);
    let foot_local = [vu(lower), VuF32::ZERO, VuF32::ZERO, VuF32::ONE];
    let pivot = rdq(c, PIVOT);
    let off = vsub(foot_local, pivot);
    let rot = rotate(hip_knee, off);
    let reached = vadd(rot, knee_pos);
    let hip_pos = bone_pos(c, model, hip_index);
    let reached_dir = vsub(reached, hip_pos);

    // The swing axis: reached-foot direction x wanted-foot direction.
    let n_reached = vnormalize(reached_dir);
    let n_wanted = vnormalize(toward_foot);
    let axis = cross(n_reached, n_wanted);
    let len = fp(VuF32::sqrt(vdot(axis, axis)));
    if eps.lt(len) {
        let axis = vscale(axis, VuF32::div(VuF32::ONE, vu(len)));
        let angle = asin(c, len)?;
        let (sin, cos) = sin_cos(c, angle * HALF)?;
        let swing = [
            vu(sin * fp(axis[0])),
            vu(sin * fp(axis[1])),
            vu(sin * fp(axis[2])),
            vu(cos),
        ];
        let hip_quat = bone_quat(c, model, hip_index);
        let swung = qmul(swing, hip_quat);
        set_bone_quat(c, model, hip_index, swung);
    }

    // The knee transform from the (swung) hip.
    let hip_quat = bone_quat(c, model, hip_index);
    let knee_rot = qmul(hip_quat, knee_quat);
    let pivot = rdq(c, PIVOT);
    let off = vsub(knee_local, pivot);
    let hip_quat = bone_quat(c, model, hip_index);
    let rot = rotate(hip_quat, off);
    let hip_pos = bone_pos(c, model, hip_index);
    let pos = vadd(rot, hip_pos);
    set_bone_pos(c, model, knee_index, pos);
    set_bone_quat(c, model, knee_index, knee_rot);
    Ok(())
}

fn a_rider_solve_leg_ik(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (r, leg, target) = (arg(c, 0), arg(c, 1), arg(c, 2));
    let blend = farg(c, 0);
    let res = rider_solve_leg_ik(c, r, leg, target, blend);
    done_void(c, ra, res);
}

// --- Rider_UpdateBoardLean. ----------------------------------------------------------------------

/// `sign(v) * max(|v| - 2|dead|, 0)`.
fn dead_zone(v: FpuF32, dead: FpuF32) -> FpuF32 {
    let dead = dead.abs();
    let dead2 = dead + dead;
    let mag = v.abs();
    let res = mag - dead2;
    if res.lt(FpuF32::ZERO) {
        FpuF32::ZERO
    } else if v.lt(FpuF32::ZERO) {
        -res
    } else {
        res
    }
}

/// `void Rider_UpdateBoardLean(Rider* r, Xform* xf)` (0x11fa10): roll (`+0x208`) and pitch
/// (`+0x1f0`) beyond twice the dead zone (`+0x214`) rotate `xf` (`{pos, quat}`) about the pivot
/// bone (`+0x8a0`) by quaternions about the X and Z axes; the spin input (`+0x250`) yaws it;
/// finally `xf.pos += +0x3b0 * scale.x * pitch * 45`.
pub fn rider_update_board_lean(c: &mut Cpu, r: u32, xf: u32) -> R<()> {
    board_lean(c, r, xf)
}

fn board_lean(c: &mut Cpu, r: u32, xf: u32) -> R<()> {
    // The inputs: roll, pitch and spin are the slew channels 2, 0 and 8, the dead zone channel 3.
    let (roll_in, pitch_in, dead, spin) = read_rider(c, r, |x| {
        let cur = |i: usize| FpuF32::from_f32(x.slewed[i].cur);
        (cur(2), cur(0), cur(3), cur(8))
    });
    let roll = dead_zone(roll_in, dead);
    let pitch = dead_zone(pitch_in, dead);
    if !pitch.eq_s(FpuF32::ZERO) || !roll.eq_s(FpuF32::ZERO) {
        lean_board(c, r, xf, roll, pitch)?;
    }
    if !spin.eq_s(FpuF32::ZERO) {
        spin_board(c, r, xf, spin)?;
    }

    // xf.pos += body offset * scale.x * (pitch input * 45)
    let (model, body) = read_rider(c, r, |x| (x.anim_model, x.ground_side));
    let scaled = pitch_in * PITCH_BODY;
    let scale_x = FpuF32::from_f32(read_model(c, model, |m| m.scale[0]));
    let k = scale_x * scaled;
    let shift = vscale(quad(body), vu(k));
    let pos = vadd(pose_pos(c, r, xf), shift);
    set_pose_pos(c, r, xf, pos);
    Ok(())
}

/// The lean rotation: the pivot bone's scaled offset less the pivot is rotated by `xf` and added
/// to its position; `xf.rot` is turned about X by the roll and about Z by the pitch (half angles
/// through `Math_SinCos`); the offset is taken back out rotated by the new orientation.
fn lean_board(c: &mut Cpu, r: u32, xf: u32, roll: FpuF32, pitch: FpuF32) -> R<()> {
    let (model, bone) = read_rider(c, r, |x| (x.anim_model, x.bone_board_root as u32));
    let at = bone_offset(c, model, bone);
    let scale = read_model(c, model, |m| m.scale).map(FpuF32::from_f32);
    let mut offset = [VuF32::ZERO; 4];
    for (i, lane) in offset.iter_mut().enumerate() {
        let b = FpuF32(at[i]);
        let s = scale[i];
        *lane = vu(b * s);
    }
    let pivot = rdq(c, PIVOT);
    let d = vsub(offset, pivot);

    // xf.pos += rotate(xf.rot, offset - pivot)
    let k_roll = lit(c, LIT_LEAN_ROLL);
    let roll_angle = roll * k_roll;
    let xf_quat = pose_quat(c, r, xf);
    let rot = rotate(xf_quat, d);
    let roll_angle = roll_angle * HALF;
    let k_pitch = lit(c, LIT_LEAN_PITCH);
    let pos = vadd(pose_pos(c, r, xf), rot);
    set_pose_pos(c, r, xf, pos);

    // xf.rot *= {X * sin, cos} of the roll
    let (sin, cos) = sin_cos(c, roll_angle)?;
    let pitch_angle = pitch * k_pitch;
    let qx = axis_quat(c, AXIS_X, sin, cos);
    let pitch_angle = pitch_angle * HALF;
    let xf_quat = pose_quat(c, r, xf);
    let turned = qmul(xf_quat, qx);
    set_pose_quat(c, r, xf, turned);

    // xf.rot *= {Z * sin, cos} of the pitch
    let (sin, cos) = sin_cos(c, pitch_angle)?;
    let qz = axis_quat(c, AXIS_Z, sin, cos);
    let xf_quat = pose_quat(c, r, xf);
    let turned = qmul(xf_quat, qz);
    set_pose_quat(c, r, xf, turned);

    // xf.pos += rotate(xf.rot, -(offset - pivot))
    let back = vscale(d, MINUS_ONE);
    let xf_quat = pose_quat(c, r, xf);
    let rot = rotate(xf_quat, back);
    let pos = vadd(pose_pos(c, r, xf), rot);
    set_pose_pos(c, r, xf, pos);
    Ok(())
}

/// The spin yaw: `xf.rot *= {X * sin, cos}` of `spin * k * 0.5`.
fn spin_board(c: &mut Cpu, r: u32, xf: u32, spin: FpuF32) -> R<()> {
    let k = lit(c, LIT_LEAN_SPIN);
    let angle = spin * k;
    let angle = angle * HALF;
    let (sin, cos) = sin_cos(c, angle)?;
    let q = axis_quat(c, AXIS_X, sin, cos);
    let xf_quat = pose_quat(c, r, xf);
    let turned = qmul(xf_quat, q);
    set_pose_quat(c, r, xf, turned);
    Ok(())
}

fn a_rider_update_board_lean(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (r, xf) = (arg(c, 0), arg(c, 1));
    let res = rider_update_board_lean(c, r, xf);
    done_void(c, ra, res);
}

// --- Rider_GetMainStateName. ---------------------------------------------------------------------

/// `char* Rider_GetMainStateName(Rider* r)` (0x11fea8): the base object's
/// `RiderBase_GetMainStateName`. A forwarding wrapper: the callee gets `a1..a3` as they came.
pub fn rider_get_main_state_name(c: &mut Cpu, r: u32, _a1: u32, _a2: u32, _a3: u32) -> R<u32> {
    let base = read_rider(c, r, |x| x.rider_handler);
    ssx3_game_visualfx::worldlightman::call_rider_base_get_main_state_name(c, base)
}

fn a_rider_get_main_state_name(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (r, a1, a2, a3) = (arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    let res = rider_get_main_state_name(c, r, a1, a2, a3);
    done_word(c, ra, res);
}

// --- cRider_getMass. -----------------------------------------------------------------------------

/// `float cRider_getMass(cRider* r)` (0x11ff98): the rider's weight from the character database,
/// scaled by the collision-toughness factor (`1.5003352 * attrib + 1`) and by the mass scale
/// (`10 * +0x2fc + 1`).
pub fn rider_get_mass(c: &mut Cpu, r: u32) -> R<FpuF32> {
    // weight = getWeight(getInterface(getInstance(), 2), r->aiIndex)
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    let lib = gcall(c, BE_GET_INSTANCE, [r])?;
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    let iface = gcall(c, BE_GET_INTERFACE, [lib, IFACE_WEIGHT])?;
    let index = read_rider(c, r, |x| x.ai_index) as u32;
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    let weight = gcall(c, BE_GET_WEIGHT, [iface, index])?;
    // attrib = getAttrib(getInterface(getInstance(), 3), r->aiIndex, r->toughnessKind)
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    let lib = gcall(c, BE_GET_INSTANCE, [0u32; 0])?;
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    let iface = gcall(c, BE_GET_INTERFACE, [lib, IFACE_COLLISION])?;
    let (index, kind) = read_rider(c, r, |x| (x.ai_index as u32, x.stats_index as u32));
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    gcall(c, BE_GET_ATTRIB, [iface, index, kind])?;
    let attrib = FpuF32(c.f[0]);

    // weight * (attrib * 1.5003352 + 1) * (massScale * 10 + 1)
    let k = lit(c, LIT_TOUGHNESS);
    let weight = FpuF32::from_i32(weight as i32);
    let scale = FpuF32::from_f32(read_rider(c, r, |x| x.boost_strength));
    let toughness = attrib * k;
    let toughness = toughness + FpuF32::ONE;
    let scale = scale * MASS_SCALE_STEP;
    let weight = weight * toughness;
    let scale = scale + FpuF32::ONE;
    Ok(weight * scale)
}

fn a_rider_get_mass(c: &mut Cpu) {
    adapt(c, e_rider_get_mass)
}

fn e_rider_get_mass(c: &mut Cpu, a: &Args) -> Done {
    let r = a.w(0);
    Ok(Out::fpu(rider_get_mass(c, r)?))
}

/// The replacements of this unit: (address, adapter, name).
/// Rider_UpdateBoardLean called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_update_board_lean(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0011fa10;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_update_board_lean)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let (r, xf) = (x0, x1);
        let res = rider_update_board_lean(c, r, xf);
        done_void(c, ra, res);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cRider_getMass called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_get_mass(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0011ff98;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_get_mass)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = x0;
        let res = rider_get_mass(c, r);
        done_float(c, ra, res);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_SolveLegIK called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_solve_leg_ik(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0011f3d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_solve_leg_ik)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let (r, leg, target) = (x0, x1, x2);
        let blend = ssx3_game_base::ps2f::FpuF32(f0);
        let res = rider_solve_leg_ik(c, r, leg, target, blend);
        done_void(c, ra, res);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0011_f3d8, a_rider_solve_leg_ik, "Rider_SolveLegIK"),
    (
        0x0011_fa10,
        a_rider_update_board_lean,
        "Rider_UpdateBoardLean",
    ),
    (
        0x0011_fea8,
        a_rider_get_main_state_name,
        "Rider_GetMainStateName",
    ),
    (0x0011_ff98, a_rider_get_mass, "cRider_getMass"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_animation::animmodel::MODEL_BONES;
    const MODEL_SCALE: u32 = 0x140;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, elf_image, put_floats};

    /// The rider offsets the fixtures write raw.
    const R_MODEL: u32 = 0x780;
    const R_ROLL: u32 = 0x208;
    const R_PITCH: u32 = 0x1f0;
    const R_DEAD_ZONE: u32 = 0x214;
    const R_SPIN: u32 = 0x250;
    const R_BODY_OFFSET: u32 = 0x3b0;
    const R_PIVOT_BONE: u32 = 0x8a0;
    const R_AI_INDEX: u32 = 0x86c;
    const R_TOUGHNESS_KIND: u32 = 0xb34;
    const R_MASS_SCALE: u32 = 0x2fc;
    const R_BASE: u32 = 0x77c;

    /// The gate word of this module's fakes and its magic.
    const GATE: u32 = DATA + 0x6590;
    const MAGIC: u32 = 0x5e07_0059;

    // Fixture data lives in `DATA+0x10000..0x40000`.
    const RIDER: u32 = DATA + 0x10000;
    const MODEL: u32 = DATA + 0x11000;
    const BONE_OFFSETS: u32 = DATA + 0x11400;
    const BONES: u32 = DATA + 0x11800;
    const LEG: u32 = DATA + 0x12000;
    const TARGET: u32 = DATA + 0x12100;
    const XF: u32 = DATA + 0x12200;
    const BASE_OBJ: u32 = DATA + 0x12400;
    const LIB: u32 = DATA + 0x12500;
    /// Where the wrappers store `v0` and `f0`.
    const RES: u32 = DATA + 0x13f00;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn putq(c: &mut Cpu, a: u32, q: [u32; 4]) {
        for (i, w) in q.iter().enumerate() {
            c.bus.write32(a + 4 * i as u32, *w);
        }
    }

    fn reg32(c: &Cpu, r: usize) -> u32 {
        c.g[r][0] as u32
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:block)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    let v: u32 = $body;
                    $c.g[V0][0] = sx(v);
                    $c.pc = $c.g[RA][0] as u32;
                }
            )*

            /// Hook the fakes into the override slots (once per process) and open the gate
            /// for this machine.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        // Math_SinCos: the sine and cosine words (functions of the angle in f12) at a0 and a1.
        fake_sin_cos s10 OVERRIDE_0031BE50 f_0031be50__generated |c| {
            let (p, q) = (reg32(c, A0), reg32(c, A1));
            let a = FpuF32(c.f[12]);
            let sin = a * HALF;
            let cos = FpuF32::ONE - sin * sin;
            c.bus.write32(p, sin.0);
            c.bus.write32(q, cos.0);
            0
        }
        // Math_Asin: f0 from f12 (pi/2 at 1.0, as the real one).
        fake_asin s10 OVERRIDE_0031C128 f_0031c128__generated |c| {
            let a = FpuF32(c.f[12]);
            c.f[0] = (a * FpuF32(0x3fc9_0fdb)).0;
            0
        }
        // RiderBase_GetMainStateName: a string address from the object.
        fake_state_name s00 OVERRIDE_00111830 f_00111830__generated |c| {
            reg32(c, A0) ^ 0x1234_5670
        }
        // BELibrary_GetInstance: the library address.
        fake_instance s01 OVERRIDE_0014DC80 f_0014dc80__generated |c| {
            let _ = &c;
            LIB
        }
        // BELibrary_GetInterface: a function of the library and the kind.
        fake_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| {
            reg32(c, A0).wrapping_mul(3) ^ (reg32(c, A1) << 8)
        }
        // BE_GetRiderCharDBWeight: an int weight from the interface and the index.
        fake_weight s01 OVERRIDE_0014EF30 f_0014ef30__generated |c| {
            ((reg32(c, A0) ^ reg32(c, A1).wrapping_mul(0x9e37)) >> 4) & 0x3ff
        }
        // BECharInt_GetAttrib5Factor: a float in f0 from the interface, index and kind.
        fake_attrib s01 OVERRIDE_00148F50 f_00148f50__generated |c| {
            let n = (reg32(c, A0) ^ reg32(c, A1) ^ reg32(c, A2).wrapping_mul(5)) & 0xff;
            c.f[0] = (FpuF32::from_i32(n as i32 - 100) * FpuF32(0x3c23_d70a)).0;
            0
        }
    }

    fn store_v0(c: &mut Cpu) {
        let v = c.g[V0][0] as u32;
        c.bus.write32(RES, v);
    }

    fn store_f0(c: &mut Cpu) {
        let v = c.f[0];
        c.bus.write32(RES, v);
    }

    fn run(
        typed: fn(&mut Cpu),
        salt: u64,
        pc: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0059_0000 ^ salt, 0);
                elf_image(c);
                arm(c);
                c.pc = pc;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                fix(c, &mut r, seed);
            },
            map,
            &[],
        );
    }

    /// `float Math_Sin(float)` (`f12` in, `f0` out), called by `Quat_Slerp`.
    const MATH_SIN: u32 = 0x0031_bf60;

    /// The old leg solver's `Quat_Slerp` runs the real port (its `Math_Asin`/`Math_Sin` calls
    /// are compared); the typed body calls its value core, so the call itself is not compared.
    /// `Math_Asin` and `Math_Sin` read only `f12`: their `a0`..`a3` are stale registers (inside
    /// the old slerp they still hold its out-buffer and quaternion pointers), compared as zero.
    fn map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            QUAT_SLERP => fakes::Map::Drop(0),
            MATH_ASIN | MATH_SIN => {
                let mut m = *r;
                m[1..5].fill(0);
                fakes::Map::As(m)
            }
            _ => fakes::kernel_map(c, r),
        }
    }

    /// A random float in `[-range, range)` (bits).
    fn rf(r: &mut Rng, range: f32) -> u32 {
        r.f32(range)
    }

    /// A random quadword with every lane in `[-range, range)`.
    fn quad(r: &mut Rng, range: f32) -> [u32; 4] {
        [rf(r, range), rf(r, range), rf(r, range), rf(r, range)]
    }

    /// A scale factor in `[0.2, 2.2)`.
    fn scale(r: &mut Rng) -> u32 {
        ((r.next_u32() % 100) as f32 * 0.02 + 0.2).to_bits()
    }

    /// The model, the bone tables, and the global axes (zero in the test image).
    fn model_fixture(c: &mut Cpu, r: &mut Rng, seed: u32, range: f32) {
        put32(c, RIDER + R_MODEL, MODEL);
        put32(c, MODEL + MODEL_BONE_OFFSETS, BONE_OFFSETS);
        c.note_block(BONE_OFFSETS, 16 * 8);
        put32(c, MODEL + MODEL_BONES, BONES);
        c.note_block(BONES, 32 * 8);
        for i in 0..4 {
            let s = if seed % 29 == 3 {
                r.edge_f32()
            } else {
                scale(r)
            };
            put32(c, MODEL + MODEL_SCALE + 4 * i, s);
        }
        for b in 0..8u32 {
            let mut q = quad(r, 30.0);
            if seed % 7 == 0 && b < 2 {
                q[0] = 0;
            }
            putq(c, BONE_OFFSETS + 16 * b, q);
            let pos = quad(r, range);
            putq(c, BONES + 32 * b, pos);
            let quat = quad(r, 1.0);
            putq(c, BONES + 32 * b + XF_QUAT, quat);
        }
        for a in [PIVOT, AXIS_X, AXIS_Z, AXIS_Y] {
            let mut q = quad(r, 1.0);
            q[3] = 0;
            if a == PIVOT {
                q = quad(r, 5.0);
            }
            putq(c, a, q);
        }
    }

    fn new_leg(c: &mut Cpu) {
        a_rider_solve_leg_ik(c);
    }

    /// `Rider_SolveLegIK`. By seed: blend exactly 1 (copy; 1 in 3), a fraction (lerp and
    /// `Quat_Slerp`) or an edge float (1 in 11); bone positions within 2, 20, 80 or 400 of the
    /// origin (the knee cosine below -1, inside, and above 1 in turn); the leg indices distinct
    /// (1 in 5), all the same bone (hip = foot: the wanted direction is zero, the swing axis
    /// is shorter than the epsilon; 1 in 5) or random in 0..4 (aliasing between foot, hip and
    /// knee writes); the x of the first two bone offsets zero for 1 in 7 (division by zero);
    /// edge scale floats for 1 in 29. The swing is taken (random geometry) and skipped (zero
    /// direction). Not reachable: a callee unwinding.
    #[test]
    fn rider_solve_leg_ik_boundary() {
        run(new_leg, 0x11f3d8, 0x0011_f3d8, 900, &|c, r, seed| {
            put_floats(
                c,
                &[
                    (GAME_GP - LIT_QUARTER_TURN, std::f32::consts::FRAC_PI_2),
                    (GAME_GP - LIT_SWING_EPS, 1e-5),
                ],
            );
            let range = [2.0f32, 20.0, 80.0, 400.0][(seed % 4) as usize];
            model_fixture(c, r, seed, range);
            let idx = match seed / 4 % 5 {
                0 => [0, 1, 2],
                1 => [3, 3, 3],
                _ => [r.next_u32() % 4, r.next_u32() % 4, r.next_u32() % 4],
            };
            for (i, v) in idx.iter().enumerate() {
                put32(c, LEG + 4 * i as u32, *v);
            }
            let pos = quad(r, range);
            putq(c, TARGET, pos);
            let quat = quad(r, 1.0);
            putq(c, TARGET + XF_QUAT, quat);
            let blend = if seed % 3 == 0 {
                0x3f80_0000
            } else if seed % 11 == 5 {
                r.edge_f32()
            } else {
                rf(r, 1.0)
            };
            c.f[12] = blend;
            c.g[A0][0] = sx(RIDER);
            c.g[A1][0] = sx(LEG);
            c.g[A2][0] = sx(TARGET);
            c.g[A3][0] = 0;
        });
    }

    fn new_lean(c: &mut Cpu) {
        a_rider_update_board_lean(c);
    }

    /// An input value of the lean: zero, inside the dead zone, large positive, large negative.
    fn lean_input(r: &mut Rng, kind: u32) -> u32 {
        match kind % 4 {
            0 => 0,
            1 => rf(r, 0.4),
            2 => (3.0 + (r.next_u32() % 100) as f32 * 0.1).to_bits(),
            _ => (-3.0 - (r.next_u32() % 100) as f32 * 0.1).to_bits(),
        }
    }

    /// `Rider_UpdateBoardLean`. By seed: roll and pitch each zero, inside the dead zone (the
    /// dead zone is 0..0.5 either sign), large positive or large negative (all 16 pairs: both
    /// signs of the dead-zone result, neither input leaning, one leaning, both); the spin input
    /// zero (1 in 3) or random; the pivot bone random in 0..4; the transform's position and
    /// quaternion random; the body offset, the pitch input and the model scale random (edge
    /// float scale for 1 in 29). Not reachable: a callee unwinding.
    #[test]
    fn rider_update_board_lean_boundary() {
        run(new_lean, 0x11fa10, 0x0011_fa10, 800, &|c, r, seed| {
            model_fixture(c, r, seed, 50.0);
            let roll = lean_input(r, seed);
            let pitch = lean_input(r, seed / 4);
            put32(c, RIDER + R_ROLL, roll);
            put32(c, RIDER + R_PITCH, pitch);
            let dead = rf(r, 0.5);
            put32(c, RIDER + R_DEAD_ZONE, dead);
            let spin = if seed % 3 == 0 { 0 } else { rf(r, 3.0) };
            put32(c, RIDER + R_SPIN, spin);
            put32(c, RIDER + R_PIVOT_BONE, r.next_u32() % 4);
            let body = quad(r, 3.0);
            putq(c, RIDER + R_BODY_OFFSET, body);
            let pos = quad(r, 50.0);
            putq(c, XF, pos);
            let quat = quad(r, 1.0);
            putq(c, XF + XF_QUAT, quat);
            c.g[A0][0] = sx(RIDER);
            c.g[A1][0] = sx(XF);
        });
    }

    fn new_name(c: &mut Cpu) {
        a_rider_get_main_state_name(c);
        store_v0(c);
    }

    /// `Rider_GetMainStateName`. One path: the base object pointer is random, `a1..a3` are
    /// random (the callee gets them as they came; the call log compares all four arguments).
    /// The result (`v0`) is stored and compared.
    #[test]
    fn rider_get_main_state_name_boundary() {
        run(new_name, 0x11fea8, 0x0011_fea8, 100, &|c, r, _| {
            let base = BASE_OBJ + 16 * (r.next_u32() % 4);
            put32(c, RIDER + R_BASE, base);
            c.g[A0][0] = sx(RIDER);
            let (a1, a2, a3) = (r.next_u32(), r.next_u32(), r.next_u32());
            c.g[A1][0] = sx(a1);
            c.g[A2][0] = sx(a2);
            c.g[A3][0] = sx(a3);
        });
    }

    fn new_mass(c: &mut Cpu) {
        a_rider_get_mass(c);
        store_f0(c);
    }

    /// `cRider_getMass`. One path: the rider's index and toughness kind random (they reach the
    /// fakes, which answer from them), the mass scale random, an edge float for 1 in 5, or zero
    /// for 1 in 7. The result (`f0`) is stored and compared.
    #[test]
    fn rider_get_mass_boundary() {
        run(new_mass, 0x11ff98, 0x0011_ff98, 300, &|c, r, seed| {
            put32(c, RIDER + R_AI_INDEX, r.next_u32());
            put32(c, RIDER + R_TOUGHNESS_KIND, r.next_u32());
            let s = if seed % 7 == 0 {
                0
            } else if seed % 5 == 0 {
                r.edge_f32()
            } else {
                rf(r, 0.5)
            };
            put32(c, RIDER + R_MASS_SCALE, s);
            c.g[A0][0] = sx(RIDER);
        });
    }
}
