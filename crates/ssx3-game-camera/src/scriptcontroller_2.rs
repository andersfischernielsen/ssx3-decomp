//! `src/camera/script/scriptcontroller.cpp`, native (`docs/plans/single-loop.md`, cluster n32,
//! list `list-n32-camera-scriptcontroller-2`): the target script camera algorithm's update
//! (`TargetScriptCameraAlgo_Update`) and view (`TargetScriptCameraAlgo_GetView`), and the
//! subject script camera algorithm's constructor, reset-for-rider and reset.
//!
//! The script camera algorithm objects stay in guest RAM where the register-level camera code
//! still reads them, through named offsets. The script camera object the target algorithm
//! follows (`cScriptObjCamera`) is typed
//! ([`ScriptObjCamera`](ssx3_game_base::script_engine::ScriptObjCamera)); its entity camera stays
//! guest. Calls into code that is still register-level (the script camera field reads, the
//! wobble jitterer, `Math_SinCos`, `Mat4_ToPosQuat`, the base script algorithm constructor and
//! its virtual methods) stay `gcall`/`gvcall`s by address, so the call logs match the old
//! bodies'. Scratch buffers a register-level callee fills (the sine / cosine pairs and the
//! translation / matrix buffers) live in a frame below `sp` at the old offsets and sizes.
//!
//! Floats: FPU arithmetic goes through [`FpuF32`] in the old operation order; the VU0 macro code
//! (vector add / subtract / scale by a register, the matrix-vector products and the rotation
//! matrix products) through [`VuF32`] lane by lane in the old instruction order. `f12` and `f13`
//! are written where the old bodies wrote them, including the scratch values the rotation matrix
//! arithmetic leaves in them, and left alone where they did not.
//!
//! Not reproduced on purpose: cycle charges, event delivery, stack frames (except the buffers
//! above), VU0 register and accumulator leftovers, FCC leftovers, and the stale argument
//! registers the old bodies leave for callees that do not read them (`a1` of the wobble update
//! calls, `a2`/`a3` of the trig and pose calls, the vtable method word the virtual calls leave in
//! `a1`/`a2`).

use crate::abi::{arg, arg64, set_ret};
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::{FpuF32, VuF32, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::script_engine::read_script_obj_camera;

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

/// `ScriptCam_TargetGetPoint(cam)` (the two target floats at `+0` / `+4` of its result).
const SCRIPT_CAM_TARGET_GET_POS: u32 = 0x0027_c2a8;
/// `ScriptCam_ReadTargetFields(cam, float* out)` (ten floats).
const SCRIPT_CAM_READ_TARGET_FIELDS: u32 = 0x0027_c300;
/// `CameraWobble_UpdateTarget(wobble, float amount)` / `_UpdateRoll(wobble, float amount)`.
const WOBBLE_UPDATE_TARGET: u32 = 0x0016_0028;
const WOBBLE_UPDATE_ROLL: u32 = 0x0016_0130;
/// `CameraWobble_GetOffset(out, wobble, f12, f13)` / `_GetAngle(wobble)`.
const WOBBLE_GET_OFFSET: u32 = 0x0016_0228;
const WOBBLE_PHASE: u32 = 0x0016_03f0;
/// `Math_SinCos(float* sin, float* cos, float x)` (`x` in `f12`).
const SIN_COS: u32 = 0x0031_be50;
/// `Mat4_ToPosQuat(out, matrix)`.
const MAT4_TO_POS_QUAT: u32 = 0x0031_b748;
/// `ScriptCameraAlgo_ctor(this)` and `CameraWobble_Init(wobble)`.
const SCRIPT_CAMERA_ALGO_CTOR: u32 = 0x0016_9418;
const CAMERA_WOBBLE_INIT: u32 = 0x0015_fff0;

// --- Guest data. -------------------------------------------------------------------------------

/// The value of `gp` the game runs with (globals are addressed relative to it).
const GP_BASE: u32 = 0x004a_30f0;
/// `gp - 0x6520`: the degree-to-radian literal of the target camera update.
const DEG_TO_RAD_OFF: u32 = 0x6520;
/// `t4mat_Identity` and the three rotation axes (`gp - 0x6ec0` / `- 0x6eb0` / `- 0x6ea0`).
const IDENTITY_MAT: u32 = 0x004f_f1a0;
const AXIS_X: u32 = 0x004f_f140;
const AXIS_Z: u32 = 0x004f_f150;
const AXIS_Y: u32 = 0x004f_f160;
/// `t4vect_Origin`, copied into a constructed subject algorithm's position quad.
const SUBJECT_POSITION_VECTOR: u32 = 0x004f_f130;

/// The script camera algorithm's object layout (target and subject share the base fields).
const SC_ROLL: u32 = 0x0;
const SC_X4: u32 = 0x4;
const SC_X8: u32 = 0x8;
const SC_ALGORITHM_TYPE: u32 = 0xc;
const SC_VTABLE: u32 = 0x10;
/// The target algorithm's script camera (the rig: typed, its camera entity, base transform and
/// rotations); the entity camera's (raw) script entity at `+0x8`.
const SC_TARGET_RIG: u32 = 0x14;
const TRACK_CAM: u32 = 0x8;
/// The position and look-at vectors, the three angles and the ten target track fields.
const SC_POS: u32 = 0x20;
const SC_TARGET: u32 = 0x30;
const SC_PITCH: u32 = 0x40;
const SC_YAW: u32 = 0x44;
const SC_X48: u32 = 0x48;
const SC_OX: u32 = 0x4c;
const SC_OY: u32 = 0x50;
const SC_OZ: u32 = 0x54;
const SC_DIST: u32 = 0x58;
const SC_R5C: u32 = 0x5c;
const SC_R60: u32 = 0x60;
const SC_R64: u32 = 0x64;
const SC_R68: u32 = 0x68;
const SC_R6C: u32 = 0x6c;
const SC_R70: u32 = 0x70;
/// The wobble sub-object of the target (`+0x74`) and subject (`+0x70`) algorithms.
const TARGET_WOBBLE: u32 = 0x74;
const SUBJECT_WOBBLE: u32 = 0x70;
/// The subject algorithm's constructor constants.
const SUBJECT_VTABLE: u32 = 0x0045_c780;
const SUBJECT_ALGORITHM_TYPE: u32 = 0x58;

/// The script camera's fields read by `TargetScriptCameraAlgo_GetView`.
const CAM_POSITION: u32 = 0x30;
const CAM_ANGLE_PITCH: u32 = 0x40;
const CAM_ANGLE_A: u32 = 0x44;
const CAM_ANGLE_B: u32 = 0x48;
const CAM_WOBBLE: u32 = 0x74;

/// The algorithm's method-table word and the two virtual slots used here: `snap` (slot 3,
/// taking the subject id in `a1`) and `update` (slot 5, no arguments).
const OBJ_VTABLE: u32 = 0x10;
const SLOT_SNAP: u32 = 3;
const SLOT_UPDATE: u32 = 5;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    FpuF32(rd32(c, GP_BASE.wrapping_sub(off)))
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

fn wrf(c: &mut Cpu, a: u32, v: FpuF32) {
    wr32(c, a, v.0);
}

/// A VU result as an FPU value (the bits move through `cfc2` / `mtc1`) and back.
fn vu(f: FpuF32) -> VuF32 {
    VuF32(f.0)
}

/// A quadword (`lq` / `lqc2`: the low four address bits are ignored).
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

/// `mula` / `madda` / `madd` with the broadcast lanes of `v`: `rows[0] * v.x + rows[1] * v.y +
/// rows[2] * v.z + rows[3] * v.w`, lane by lane.
fn vecmat(rows: &[V4; 4], v: V4) -> V4 {
    let mut out = [VuF32::ZERO; 4];
    for (i, o) in out.iter_mut().enumerate() {
        let acc = rows[0][i] * v[0];
        let acc = VuF32::madd(acc, rows[1][i], v[1]);
        let acc = VuF32::madd(acc, rows[2][i], v[2]);
        *o = VuF32::madd(acc, rows[3][i], v[3]);
    }
    out
}

/// The axis-angle rotation matrix the old bodies build from `Math_SinCos`: row 0 is
/// `(t x x + cos, t y x - s z, t z x + s y)`, row 1 `(t x y + s z, t y y + cos, t z y - s x)`,
/// row 2 `(t x z - s y, t y z + s x, t z z + cos)`, row 3 `(0, 0, 0, 1)` with `t = 1 - cos`.
fn rotation_matrix(sin: FpuF32, cos: FpuF32, ax: FpuF32, ay: FpuF32, az: FpuF32) -> [V4; 4] {
    let t = FpuF32::ONE - cos;
    let tz = t * az;
    let tx = t * ax;
    let ty = t * ay;
    let sz = sin * az;
    let sx_ = sin * ax;
    let tzz = tz * az;
    let txz = tx * az;
    let tzx = tz * ax;
    let txx = tx * ax;
    let tyz = ty * az;
    let tyx = ty * ax;
    let sy = sin * ay;
    let tzy = tz * ay;
    let txy = tx * ay;
    let tyy = ty * ay;
    let w = |f: FpuF32| vu(f);
    let z = VuF32::ZERO;
    [
        [w(txx + cos), w(tyx - sz), w(tzx + sy), z],
        [w(txy + sz), w(tyy + cos), w(tzy - sx_), z],
        [w(txz - sy), w(tyz + sx_), w(tzz + cos), z],
        [z, z, z, VuF32::ONE],
    ]
}

/// The rows of `m` transformed by every row of `rot` (the matrix product the old bodies build
/// with `mula` / `madda` / `madd`).
fn rotate_matrix(m: &[V4; 4], rot: &[V4; 4]) -> [V4; 4] {
    [
        vecmat(m, rot[0]),
        vecmat(m, rot[1]),
        vecmat(m, rot[2]),
        vecmat(m, rot[3]),
    ]
}

/// Run `f` with a scratch frame of `size` bytes below `sp` (the buffers a register-level callee
/// reads and fills, at the offsets the old body used); `sp` is put back.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

/// One `rot_axis` step of the script camera view: `Math_SinCos` of `angle` into `sin_at` /
/// `cos_at`, the axis-angle matrix about `axis_addr`, and `m = m * r`. The FPU scratch words
/// `f12` / `f13` are left as `sin * ax` / `sin * az` after the matrix build, as the old body's
/// scalar arithmetic does.
fn rotate_axis(
    c: &mut Cpu,
    m: &mut [V4; 4],
    axis_addr: u32,
    angle: FpuF32,
    sin_at: u32,
    cos_at: u32,
) -> R<()> {
    c.f[12] = angle.0;
    gcall(c, SIN_COS, [sin_at, cos_at])?;
    let sin = rdf(c, sin_at);
    let cos = rdf(c, cos_at);
    let ax = rdf(c, axis_addr);
    let ay = rdf(c, axis_addr + 4);
    let az = rdf(c, axis_addr + 8);
    c.f[12] = (sin * ax).0;
    c.f[13] = (sin * az).0;
    let rot = rotation_matrix(sin, cos, ax, ay, az);
    *m = rotate_matrix(m, &rot);
    Ok(())
}

// --- TargetScriptCameraAlgo_Update. ------------------------------------------------------------

/// `void TargetScriptCameraAlgo_Update(ScriptCameraAlgo* this)` (0x169db0): take the target
/// camera's two position floats and its ten track fields, convert the rig's degree angles to
/// radians and add its offsets, transform the track offset vector through the rig's orbit
/// matrix into `this->pos` (+0x20), build the look-at direction from the yaw and the second
/// angle and set `this->target` (+0x30), then apply the two wobble parameters.
pub fn target_script_camera_algo_update(c: &mut Cpu, this: u32) -> R<()> {
    framed(c, 0xb0, |c, buf| {
        let rig = rd32(c, this + SC_TARGET_RIG);
        let track = read_script_obj_camera(c, rig, |o| o.camera_entity);
        let cam = rd32(c, track.wrapping_add(TRACK_CAM));
        let f = gcall(c, SCRIPT_CAM_TARGET_GET_POS, [cam])?;
        let v0 = rdf(c, f);
        let v1 = rdf(c, f + 4);
        wrf(c, this + SC_X4, v0);
        wrf(c, this + SC_X8, v1);
        gcall(c, SCRIPT_CAM_READ_TARGET_FIELDS, [cam, this + SC_OX])?;

        let f0 = rdf(c, f);
        let r68 = rdf(c, this + SC_R68);
        let deg = lit(c, DEG_TO_RAD_OFF);
        wrf(c, this + SC_X4, f0);
        let roll = r68 * deg;
        let r60 = rdf(c, this + SC_R60);
        let f1 = rdf(c, f + 4);
        let rig_ptr = rd32(c, this + SC_TARGET_RIG);
        let (rig_matrix, rig_pitch, rig_a, rig_b) = read_script_obj_camera(c, rig_ptr, |o| {
            (
                o.base_transform,
                FpuF32::from_f32(o.base_rot_x),
                FpuF32::from_f32(o.base_rot_y),
                FpuF32::from_f32(o.base_rot_z),
            )
        });
        let r60rad = r60 * deg;
        wrf(c, this + SC_X8, f1);
        wrf(c, this + SC_ROLL, roll);
        let r5c = rdf(c, this + SC_R5C);
        let r5crad = r5c * deg;
        let r64 = rdf(c, this + SC_R64);
        let yaw = r60rad + rig_b;
        let ox = rdf(c, this + SC_OX);
        let r64rad = r64 * deg;
        let oy = rdf(c, this + SC_OY);
        let oz = rdf(c, this + SC_OZ);
        wrf(c, this + SC_YAW, yaw);
        let x48 = r5crad + rig_a;
        wrf(c, this + SC_X48, x48);
        let pitch = r64rad + rig_pitch;
        wrf(c, this + SC_PITCH, pitch);

        let v = [vu(ox), vu(oy), vu(oz), VuF32::ONE];
        let m = rig_matrix.map(lanes);
        wrq(c, this + SC_POS, vecmat(&m, v));

        c.f[12] = rdf(c, this + SC_YAW).0;
        gcall(c, SIN_COS, [buf + 0x40, buf + 0x44])?;
        c.f[12] = rdf(c, this + SC_X48).0;
        gcall(c, SIN_COS, [buf + 0x48, buf + 0x4c])?;
        let s0 = rdf(c, buf + 0x40);
        let c0 = rdf(c, buf + 0x44);
        let s1 = rdf(c, buf + 0x48);
        let c1 = rdf(c, buf + 0x4c);
        let dx = c1 * c0;
        let dy = c1 * s0;
        let d = [vu(dx), vu(dy), vu(s1), VuF32::ZERO];
        let dist = rdf(c, this + SC_DIST);
        let scaled = vscale(d, vu(dist));
        let pos = rdq(c, this + SC_POS);
        wrq(c, this + SC_TARGET, vsub(pos, scaled));

        c.f[12] = rdf(c, this + SC_R6C).0;
        gcall(c, WOBBLE_UPDATE_TARGET, [this + TARGET_WOBBLE])?;
        c.f[12] = rdf(c, this + SC_R70).0;
        gcall(c, WOBBLE_UPDATE_ROLL, [this + TARGET_WOBBLE])?;
        Ok(())
    })
}

// --- TargetScriptCameraAlgo_GetView. -----------------------------------------------------------

/// `tPose* TargetScriptCameraAlgo_GetView(tPose* out, Camera* cam)` (0x169f88): the target
/// script camera's pose. The identity matrix is translated by `cam->position` plus the wobble's
/// position offset, rotated by Roll (+0x40) plus the wobble's phase about X, by -Pitch (+0x48)
/// about Y and by Heading (+0x44) about Z, and converted to `out` with `Mat4_ToPosQuat`. Returns
/// `out` (all 64 bits of the incoming pointer).
pub fn target_script_camera_get_view(c: &mut Cpu, out: u64, cam: u32) -> R<u64> {
    framed(c, 0x150, |c, buf| {
        let mut m = [
            rdq(c, IDENTITY_MAT),
            rdq(c, IDENTITY_MAT + 0x10),
            rdq(c, IDENTITY_MAT + 0x20),
            rdq(c, IDENTITY_MAT + 0x30),
        ];
        let angle_a = rdf(c, cam + CAM_ANGLE_A);
        let angle_b = rdf(c, cam + CAM_ANGLE_B);
        c.f[12] = angle_a.0;
        c.f[13] = angle_b.0;
        let wobble = cam + CAM_WOBBLE;
        gcall(c, WOBBLE_GET_OFFSET, [buf + 0x50, wobble])?;
        let offset = rdq(c, buf + 0x50);
        let pos = rdq(c, cam + CAM_POSITION);
        m[3] = vecmat(&m, vadd(pos, offset));

        gcall(c, WOBBLE_PHASE, [wobble])?;
        let phase = FpuF32(c.f[0]);
        let pitch = rdf(c, cam + CAM_ANGLE_PITCH) + phase;
        rotate_axis(c, &mut m, AXIS_X, pitch, buf + 0xb0, buf + 0xb4)?;
        let roll = -rdf(c, cam + CAM_ANGLE_B);
        rotate_axis(c, &mut m, AXIS_Z, roll, buf + 0xb8, buf + 0xbc)?;
        let yaw = rdf(c, cam + CAM_ANGLE_A);
        rotate_axis(c, &mut m, AXIS_Y, yaw, buf + 0xc0, buf + 0xc4)?;

        for (i, row) in m.iter().enumerate() {
            wrq(c, buf + 0x10 * i as u32, *row);
        }
        gcall(c, MAT4_TO_POS_QUAT, [out as u32, buf])?;
        Ok(out)
    })
}

// --- SubjectScriptCameraAlgo_ctor. -------------------------------------------------------------

/// `SubjectScriptCameraAlgo* SubjectScriptCameraAlgo_ctor(SubjectScriptCameraAlgo* this)`
/// (0x16a458): construct the script algorithm base, install the subject method table and
/// wobble, copy the origin vector into `this->+0x30`, set the algorithm type (0x58) and clear
/// the three angles (+0x40..+0x48). Returns `this`.
pub fn subject_script_camera_algo_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    gcall(c, SCRIPT_CAMERA_ALGO_CTOR, [this])?;
    wr32(c, this + SC_VTABLE, SUBJECT_VTABLE);
    gcall(c, CAMERA_WOBBLE_INIT, [this + SUBJECT_WOBBLE])?;
    let quad = rdq(c, SUBJECT_POSITION_VECTOR);
    wr32(c, this + SC_ALGORITHM_TYPE, SUBJECT_ALGORITHM_TYPE);
    wrq(c, this + SC_TARGET, quad);
    wr32(c, this + SC_PITCH, 0);
    wr32(c, this + SC_YAW, 0);
    wr32(c, this + SC_X48, 0);
    Ok(this)
}

// --- SubjectScriptCameraAlgo_ResetForRider. ----------------------------------------------------

/// `void SubjectScriptCameraAlgo_ResetForRider(SubjectScriptCameraAlgo* this)`
/// (0x16a4b8): call the algorithm's virtual `snap` / reset-for-rider method (slot 5 at
/// `this->+0x10`, offset `+0x28`) with the adjusted `this`. The callee's result is left in `v0`.
pub fn subject_script_camera_algo_reset_for_rider(c: &mut Cpu, this: u32) -> R<()> {
    gvcall(c, this, OBJ_VTABLE, SLOT_UPDATE, &[])?;
    Ok(())
}

// --- SubjectScriptCameraAlgo_Reset. ------------------------------------------------------------

/// `void SubjectScriptCameraAlgo_Reset(SubjectScriptCameraAlgo* this)` (0x16a4e0): call the
/// algorithm's virtual `snap` method (slot 3 at `this->+0x10`, offset `+0x18`) with subject id
/// 0. The callee's result is left in `v0`.
pub fn subject_script_camera_algo_reset(c: &mut Cpu, this: u32) -> R<()> {
    gvcall(c, this, OBJ_VTABLE, SLOT_SNAP, &[0])?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that returns a 32-bit value.
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// Finish a function that returns nothing, leaving the last callee's `v0` intact.
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_target_script_camera_algo_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = target_script_camera_algo_update(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_target_script_camera_get_view(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = target_script_camera_get_view(c, arg64(c, 0), arg(c, 1));
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_subject_script_camera_algo_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = subject_script_camera_algo_ctor(c, arg(c, 0));
    done(c, ra, r);
}

fn a_subject_script_camera_algo_reset_for_rider(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = subject_script_camera_algo_reset_for_rider(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_subject_script_camera_algo_reset(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = subject_script_camera_algo_reset(c, arg(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0016_9db0,
        a_target_script_camera_algo_update,
        "TargetScriptCameraAlgo_Update",
    ),
    (
        0x0016_9f88,
        a_target_script_camera_get_view,
        "TargetScriptCameraAlgo_GetView",
    ),
    (
        0x0016_a458,
        a_subject_script_camera_algo_ctor,
        "SubjectScriptCameraAlgo_ctor",
    ),
    (
        0x0016_a4b8,
        a_subject_script_camera_algo_reset_for_rider,
        "SubjectScriptCameraAlgo_ResetForRider",
    ),
    (
        0x0016_a4e0,
        a_subject_script_camera_algo_reset,
        "SubjectScriptCameraAlgo_Reset",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, adopt_stale, fill, put_vec};
    use ssx3_game_base::script_engine::ScriptObjCamera;

    /// The script camera's (`cScriptObjCamera`) camera entity, base transform and rotations,
    /// where the fixture writes them raw.
    const RIG_TRACK: u32 = 0x14;
    const RIG_MATRIX: u32 = 0x30;
    const RIG_PITCH: u32 = 0x70;
    const RIG_A: u32 = 0x74;
    const RIG_B: u32 = 0x78;

    const SEEDS: u32 = 80;
    /// The gate word of this unit's fakes (the real bodies run when it is off).
    const GATE: u32 = DATA + 0x4710;
    const MAGIC: u32 = 0x5e32_0002;

    // Private fixture data, inside DATA+0x1740000..DATA+0x1780000.
    const PRIV: u32 = DATA + 0x174_0000;
    const SELF: u32 = PRIV;
    const RIG: u32 = PRIV + 0x100;
    const TRACK: u32 = PRIV + 0x200;
    const CAM: u32 = PRIV + 0x240;
    const FVAL: u32 = PRIV + 0x340;
    const CTAB: u32 = PRIV + 0x380;
    const WOB_VAL: u32 = PRIV + 0x400;
    const MAT_COPY: u32 = PRIV + 0x440;
    const OUT: u32 = PRIV + 0x480;
    const OBJ: u32 = PRIV + 0x500;
    const VT: u32 = PRIV + 0x700;
    const JOURNAL: u32 = PRIV + 0x780;

    /// The real implementations of the two virtual slots used by the reset wrappers.
    const UPDATE_V05: u32 = 0x0016_a510;
    const SNAP_V03: u32 = 0x0016_a4b8;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn fc(x: f32) -> FpuF32 {
        FpuF32::from_f32(x)
    }

    /// A finite float bit pattern (ordinary values, zeros and negatives).
    fn rf(r: &mut Rng) -> u32 {
        const V: [f32; 12] = [
            0.0, 0.5, 1.0, -1.0, 2.0, 100.0, -50.0, 0.25, 3.5, 300.0, 0.0078125, 127.0,
        ];
        V[(r.next_u32() as usize) % V.len()].to_bits()
    }

    fn rq(c: &mut Cpu, r: &mut Rng, a: u32) -> [u32; 4] {
        let v = [rf(r), rf(r), rf(r), rf(r)];
        put_vec(c, a, v);
        v
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn answer_f(c: &mut Cpu, bits: u32) {
        c.f[0] = bits;
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body
                }
            )*

            /// Hook the fakes into the override slots (once per process) and open the gate for
            /// this machine.
            fn arm(c: &mut Cpu) {
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_target_get_pos s07 OVERRIDE_0027C2A8 f_0027c2a8__generated |c| {
            answer(c, FVAL);
        };
        fake_read_target_fields s07 OVERRIDE_0027C300 f_0027c300__generated |c| {
            let dst = c.g[A1][0] as u32;
            for i in 0..10u32 {
                let v = c.bus.read32(CTAB + 4 * i);
                c.bus.write32(dst + 4 * i, v);
            }
            answer(c, 0);
        };
        fake_wobble_update_target s01 OVERRIDE_00160028 f_00160028__generated |c| {
            let this = c.g[A0][0] as u32;
            let amount = c.f[12];
            c.bus.write32(this + 0x18, amount);
            c.bus.write32(this + 0x20, amount);
            answer(c, 0);
        };
        fake_wobble_update_roll s01 OVERRIDE_00160130 f_00160130__generated |c| {
            let this = c.g[A0][0] as u32;
            c.bus.write32(this + 0x1c, c.f[12]);
            answer(c, 0);
        };
        fake_wobble_get_offset s01 OVERRIDE_00160228 f_00160228__generated |c| {
            let out = c.g[A0][0] as u32;
            let q = c.bus.read128(WOB_VAL);
            c.bus.write128(out, q);
            answer(c, out);
        };
        fake_wobble_phase s01 OVERRIDE_001603F0 f_001603f0__generated |c| {
            let this = c.g[A0][0] as u32;
            let v = c.bus.read32(this + 0x1c);
            answer_f(c, v);
        };
        fake_sincos s10 OVERRIDE_0031BE50 f_0031be50__generated |c| {
            let x = FpuF32(c.f[12]);
            let sp = c.g[A0][0] as u32;
            let cp = c.g[A1][0] as u32;
            c.bus.write32(sp, (x * fc(0.75) - fc(0.125)).0);
            c.bus.write32(cp, (x * fc(0.5) + fc(0.25)).0);
            answer(c, 0);
        };
        fake_mat4_to_pos_quat s10 OVERRIDE_0031B748 f_0031b748__generated |c| {
            let out = c.g[A0][0] as u32;
            let m = c.g[A1][0] as u32;
            for i in 0..4u32 {
                let q = c.bus.read128(m + 0x10 * i);
                c.bus.write128(MAT_COPY + 0x10 * i, q);
            }
            let a = c.bus.read32(m);
            let b = c.bus.read32(m + 0x3c);
            c.bus.write32(out, a ^ 0x1111_0000);
            c.bus.write32(out + 4, b ^ 0x2222_0000);
            answer(c, out);
        };
        fake_script_camera_algo_ctor s02 OVERRIDE_00169418 f_00169418__generated |c| {
            let this = c.g[A0][0] as u32;
            for i in 0..0x12u32 {
                c.bus.write32(this + 4 * i, 0x1100_0000 + 4 * i);
            }
            answer(c, this);
        };
        fake_camera_wobble_init s01 OVERRIDE_0015FFF0 f_0015fff0__generated |c| {
            let this = c.g[A0][0] as u32;
            for i in 0..0xcu32 {
                c.bus.write32(this + 4 * i, 0x2200_0000 + 4 * i);
            }
            answer(c, this);
        };
        fake_update_v05 s02 OVERRIDE_0016A510 f_0016a510__generated |c| {
            let this = c.g[A0][0] as u32;
            c.bus.write32(JOURNAL, this);
            answer(c, this);
        };
        fake_snap_v03 s02 OVERRIDE_0016A4B8 f_0016a4b8__generated |c| {
            let this = c.g[A0][0] as u32;
            let subject = c.g[A1][0] as u32;
            c.bus.write32(JOURNAL, this);
            c.bus.write32(JOURNAL + 4, subject);
            answer(c, this);
        };
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), then `fix`.
    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            old,
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e32_0000 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Target update fixture: the rig/track/camera chain, the ten target fields, the rig's
    /// matrix and degree offsets, the two returned position floats, and the degree-to-radian
    /// literal. Reaches the whole straight-line body and all six calls; the unwind branches after
    /// the calls are not reached because the gated fakes always return.
    fn fix_target_update(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fill(c, r, SELF, 0x40);
        fill(c, r, RIG, 0x40);
        fill(c, r, TRACK, 0x10);
        fill(c, r, CAM, 0x10);
        put32(c, SELF + SC_TARGET_RIG, RIG);
        put32(c, RIG + RIG_TRACK, TRACK);
        put32(c, TRACK + TRACK_CAM, CAM);
        for i in 0..16u32 {
            put32(c, RIG + RIG_MATRIX + 4 * i, rf(r));
        }
        put32(c, RIG + RIG_PITCH, rf(r));
        put32(c, RIG + RIG_A, rf(r));
        put32(c, RIG + RIG_B, rf(r));
        // Half the seeds: the rig is a live typed object with wrong bytes behind it.
        if seed % 2 == 1 {
            adopt_stale::<ScriptObjCamera>(c, RIG);
        }
        for i in 0..10u32 {
            put32(c, CTAB + 4 * i, rf(r));
        }
        put32(c, FVAL, rf(r));
        put32(c, FVAL + 4, rf(r));
        put32(c, GAME_GP - DEG_TO_RAD_OFF, rf(r));
        c.f[12] = rf(r);
        c.f[13] = rf(r);
        c.g[A0][0] = sx(SELF);
    }

    /// Target view fixture: the identity base matrix, the three axes, the script camera's
    /// position/angles/wobble phase, the wobble offset quad, and the output/matrix records.
    /// Reaches the whole straight-line body (wobble offset, phase, three rotations, pose
    /// conversion); the unwind branches after the calls are not reached.
    fn fix_target_get_view(c: &mut Cpu, r: &mut Rng, _seed: u32) {
        for i in 0..4u32 {
            rq(c, r, IDENTITY_MAT + 0x10 * i);
        }
        for base in [AXIS_X, AXIS_Z, AXIS_Y] {
            for i in 0..4u32 {
                put32(c, base + 4 * i, rf(r));
            }
        }
        fill(c, r, CAM, 0x40);
        put_vec(c, CAM + CAM_POSITION, [rf(r), rf(r), rf(r), rf(r)]);
        put32(c, CAM + CAM_ANGLE_PITCH, rf(r));
        put32(c, CAM + CAM_ANGLE_A, rf(r));
        put32(c, CAM + CAM_ANGLE_B, rf(r));
        put32(c, CAM + CAM_WOBBLE + 0x1c, rf(r));
        put_vec(c, WOB_VAL, [rf(r), rf(r), rf(r), rf(r)]);
        fill(c, r, OUT, 0x10);
        fill(c, r, MAT_COPY, 0x10);
        c.f[12] = rf(r);
        c.f[13] = rf(r);
        c.g[A0][0] = sx(OUT);
        c.g[A1][0] = sx(CAM);
    }

    /// Subject constructor fixture: random object words and the origin vector at 0x4ff130.
    /// Reaches both calls and every store; the unwind branches after the calls are not reached.
    fn fix_subject_ctor(c: &mut Cpu, r: &mut Rng, _seed: u32) {
        fill(c, r, OBJ, 0x40);
        put_vec(c, SUBJECT_POSITION_VECTOR, [rf(r), rf(r), rf(r), rf(r)]);
        c.g[A0][0] = sx(OBJ);
    }

    /// Reset-for-rider fixture: an object with a method table whose slot 5 points at the real
    /// update implementation (`0x16a510`, gated). Reaches the single virtual call; the unwind
    /// branch after it is not reached.
    fn fix_reset_for_rider(c: &mut Cpu, r: &mut Rng, _seed: u32) {
        fill(c, r, OBJ, 0x20);
        put32(c, OBJ + OBJ_VTABLE, VT);
        fill(c, r, VT, 0x10);
        let d = ((r.next_u32() % 17) as i32 - 8) * 4;
        c.bus.write16(VT + 0x28, d as i16 as u16);
        put32(c, VT + 0x2c, UPDATE_V05);
        put32(c, JOURNAL, 0);
        c.g[A0][0] = sx(OBJ);
    }

    /// Reset fixture: an object with a method table whose slot 3 points at the real snap
    /// implementation (`0x16a4b8`, gated); the fake journals the subject argument. Reaches the
    /// single virtual call; the unwind branch after it is not reached.
    fn fix_reset(c: &mut Cpu, r: &mut Rng, _seed: u32) {
        fill(c, r, OBJ, 0x20);
        put32(c, OBJ + OBJ_VTABLE, VT);
        fill(c, r, VT, 0x10);
        let d = ((r.next_u32() % 17) as i32 - 8) * 4;
        c.bus.write16(VT + 0x18, d as i16 as u16);
        put32(c, VT + 0x1c, SNAP_V03);
        put32(c, JOURNAL, 0);
        put32(c, JOURNAL + 4, 0xffff_ffff);
        c.g[A0][0] = sx(OBJ);
    }

    #[test]
    fn target_script_camera_algo_update_boundary() {
        run(
            ssx3_ee::s02::f_00169db0__generated,
            a_target_script_camera_algo_update,
            0x0016_9db0,
            &fix_target_update,
        );
    }

    #[test]
    fn target_script_camera_get_view_boundary() {
        run(
            ssx3_ee::s02::f_00169f88__generated,
            a_target_script_camera_get_view,
            0x0016_9f88,
            &fix_target_get_view,
        );
    }

    #[test]
    fn subject_script_camera_algo_ctor_boundary() {
        run(
            ssx3_ee::s02::f_0016a458__generated,
            a_subject_script_camera_algo_ctor,
            0x0016_a458,
            &fix_subject_ctor,
        );
    }

    #[test]
    fn subject_script_camera_algo_reset_for_rider_boundary() {
        run(
            ssx3_ee::s02::f_0016a4b8__generated,
            a_subject_script_camera_algo_reset_for_rider,
            0x0016_a4b8,
            &fix_reset_for_rider,
        );
    }

    #[test]
    fn subject_script_camera_algo_reset_boundary() {
        run(
            ssx3_ee::s02::f_0016a4e0__generated,
            a_subject_script_camera_algo_reset,
            0x0016_a4e0,
            &fix_reset,
        );
    }
}
