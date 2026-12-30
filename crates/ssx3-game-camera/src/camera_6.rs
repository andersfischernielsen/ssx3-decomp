//! `src/camera/camera.cpp`, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-camera-camera-6`): the rider camera target's remaining getters, the fixed-direction
//! eye placement, the manual (free-fly and orbit) cameras' view and update, the idle, lazy,
//! look-back and mid left / right chase cameras' updates and the matching `ResetForRider`s.
//!
//! The camera algorithms and the rider camera target stay in guest RAM where the register-level
//! code still reads them, through named offsets. Calls into code that is still register-level
//! (the chase passes, the maths library, the input reader, the rig's virtual methods) stay
//! `gcall`s by address, so the call logs match the old bodies'. The float arguments the chase
//! passes read (`f12`..`f19`) are set where the old bodies set them and left alone where they did
//! not. Buffers a register-level callee reads or fills through a pointer (the gathered rider state
//! `info`, the vectors the rig's methods write, the sine / cosine pair, the matrix of
//! `Mat4_ToPosQuat`) are lent guest memory (`scratch::lend`), read back at once; everything else
//! is a Rust value.
//!
//! Floats: FPU arithmetic goes through [`FpuF32`] in the old operation order; the VU0 macro code
//! (vector add / subtract / scale by a register, the four-lane dot product built from `adda` /
//! `madda` / `madd` with `vf6.x = 1`, the cross products from `opmula` / `opmsub`, the matrix
//! product) through [`VuF32`] lane by lane in the old instruction order.
//!
//! Not reproduced on purpose: cycle charges, event delivery, stack frames (only the lent buffers
//! above; the eye the `ResetForRider`s stored in their frames, which nothing read), VU0 register
//! and accumulator leftovers, FCC leftovers and the scratch values the old bodies left in registers
//! (`f13` at the free camera's `fSinCos` / `Mat4_ToPosQuat` calls, which the callees do not read).
//! The `ResetForRider`s compare and pass the subject id as the 64-bit value the old bodies used
//! (`int64_t id` in the C++).

use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::camera_target::target_rider;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::race::{
    GameCamera, GameModule, read_air_predictor, read_chase, read_rider, with_chase,
};
use ssx3_game_base::replay::read_replay;
use ssx3_game_base::scratch::lend;
use ssx3_game_base::view_man::view_camera;

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

/// The lent bytes of the gathered rider state (`cChaseSetup`, 0x68 bytes).
const SETUP_BYTES: u32 = 0x70;

/// Load the float registers a register-level callee reads (`f12`..`f19`): the values are all
/// computed before the first register is written.
macro_rules! setf {
    ($c:ident, [$(($r:expr, $v:expr)),* $(,)?] $(,)?) => {{
        let regs = [$(($r as usize, $v)),*];
        for (r, v) in regs.iter() {
            $c.f[*r] = v.0;
        }
    }};
}

// --- Guest functions still called by address. ------------------------------------------------

/// `Math_Cos(x)` / `Math_Sin(x)` (`f12` in, `f0` out).
const MATH_COS: u32 = 0x0031_c040;
const MATH_SIN: u32 = 0x0031_bf60;
/// `fSinCos(float* sin, float* cos, float x)` (`x` in `f12`).
#[cfg(test)]
const SIN_COS: u32 = 0x0031_be50;
/// `Mat4_ToPosQuat(out, matrix)` (`tPose::tPose`).
#[cfg(test)]
const MAT4_TO_POS_QUAT: u32 = 0x0031_b748;
/// `ChaseCameraAlgorithm_GatherRiderState(this, info)` (`f12`..`f19` tuning).
const GATHER_RIDER_STATE: u32 = 0x0016_2568;
/// `ChaseCameraAlgorithm_ResetForRider(this, id)` (`id` is 64 bits) and
/// `ChaseCameraAlgorithm_InitFromRider(this, f12, f13)`.
const ALGORITHM_RESET_FOR_RIDER: u32 = 0x0016_6c60;

// --- Guest data. -------------------------------------------------------------------------------

/// The value of `gp` the game runs with (globals are addressed relative to it).
const GP_BASE: u32 = 0x004a_30f0;
/// `SSXApp` (the pointer at `gp - 0x848`): its `Game` (`+0x84`); the game's player table
/// (`+0x28`, whose `+0x28` is the controlling pad's index), the app's pad table (`+0xb0`) and the
/// game's camera object (`+0x84`).
const SSX_APP: u32 = GP_BASE - 0x848;
const APP_GAME: u32 = 0x84;
const APP_PADS: u32 = 0xb0;
#[cfg(test)]
const GAME_PLAYERS: u32 = 0x28;
#[cfg(test)]
const PLAYERS_PAD_INDEX: u32 = 0x28;
#[cfg(test)]
const GAME_CAMERAS: u32 = 0x84;
/// The identity matrix (`0x4ff1a0`), the free camera's pitch axis (`0x4ff150`), world up
/// (`0x4ff160`) and the side axis next to it (`0x4ff140`).
const IDENTITY: u32 = 0x004f_f1a0;
const PITCH_AXIS: u32 = 0x004f_f150;
const WORLD_UP: u32 = 0x004f_f160;
const WORLD_SIDE: u32 = 0x004f_f140;
/// The orbit camera's globals: heading, pitch and distance.
const G_HEADING: u32 = GP_BASE - 0x1e74;
const G_PITCH: u32 = GP_BASE - 0x1e70;
const G_DISTANCE: u32 = GP_BASE - 0x1e6c;

// The view manager: the first camera (`PlayerCamera[0]`, `+4`), its controller (`+0xa4`) and the
// controller's input reader (`+0xc`).
#[cfg(test)]
const CAMS_FIRST: u32 = 4;
#[cfg(test)]
const CAM_CONTROLLER_A: u32 = 0xa4;
const CONTROLLER_INPUT: u32 = 0xc;

// The rider camera target (`camera_target::RiderCameraTarget`): its rider.
#[cfg(test)]
const TARGET_RIDER: u32 = 0x4;

// The algorithm (`ChaseCameraAlgorithm` and the manual cameras).
/// The chase algorithm's vtable word; its other fields are `ChaseAlgorithm` fields.
const CA_VTABLE: u32 = 0x10;
/// The manual camera's position, pitch and heading.
const MC_POS: u32 = 0x20;
const MC_PITCH: u32 = 0x30;
const MC_HEADING: u32 = 0x34;
/// The rig's owner (`+4`) and the rider object inside it (`+0x6c0`, method 7 answers the AI index).
const RIG_OWNER: u32 = 0x4;
const OWNER_RIDER: u32 = 0x6c0;
const SLOT_RIDER_INDEX: u32 = 7;
/// The rig's methods called with an output vector: position (slot 1) and front (slot 4).
const SLOT_POSITION: u32 = 1;
const SLOT_FRONT: u32 = 4;
/// The algorithm's own method 5 (notify).
const SLOT_NOTIFY: u32 = 5;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

fn wrf(c: &mut Cpu, a: u32, v: FpuF32) {
    wr32(c, a, v.0);
}

/// A `.lit4` constant at `gp - off`.
fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    rdf(c, GP_BASE.wrapping_sub(off))
}

/// An FPU constant.
fn fc(x: f32) -> FpuF32 {
    FpuF32::from_f32(x)
}

/// A VU result as an FPU value (the bits move through `cfc2` / `mtc1`) and back.
fn fp(v: VuF32) -> FpuF32 {
    FpuF32(v.0)
}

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

/// A `ChaseAlgorithm` vector field (float bits) as VU lanes, and back.
fn vq(a: [u32; 4]) -> V4 {
    a.map(VuF32)
}

fn uq(v: V4) -> [u32; 4] {
    v.map(|x| x.0)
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

/// The four-lane dot product the old bodies build in `vf4.x`: `vmul`, then `adda.x` (lane x plus
/// lane y), `madda.x` and `madd.x` with `vf6.x = 1` (plus lane z, plus lane w).
fn vdot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// `sqrt(dot(a, a))` through the VU's `sqrt` (Q).
fn vlength(a: V4) -> VuF32 {
    VuF32::sqrt(vdot(a, a))
}

/// `opmula` then `opmsub` (`vf4 = a`, `vf5 = b`): the x, y, z lanes of `a x b`.
fn cross3(a: &V4, b: &V4) -> [VuF32; 3] {
    let acc = [a[1] * b[2], a[2] * b[0], a[0] * b[1]];
    [
        VuF32::msub(acc[0], b[1], a[2]),
        VuF32::msub(acc[1], b[2], a[0]),
        VuF32::msub(acc[2], b[0], a[1]),
    ]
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

/// `fSinCos(x, &sin, &cos)` (`x` in `f12`): the two words it writes, lent and read back.
fn sin_cos(c: &mut Cpu, x: FpuF32) -> R<(FpuF32, FpuF32)> {
    c.f[12] = x.0;
    lend(c, 0x10, |c, at| -> R<(FpuF32, FpuF32)> {
        ssx3_game_util::math_sincos::call_sin_cos(c, at, at + 4, c.f[12])?;
        Ok((rdf(c, at), rdf(c, at + 4)))
    })
}

/// `GatherRiderState(this, info)`: the gathered state, lent for the call; `read` takes what the
/// caller needs from it.
fn gather<T>(c: &mut Cpu, this: u32, read: impl FnOnce(&mut Cpu, u32) -> T) -> R<T> {
    lend(c, SETUP_BYTES, |c, info| -> R<T> {
        gcall(c, GATHER_RIDER_STATE, [this, info])?;
        Ok(read(c, info))
    })
}

/// `Math_Cos` / `Math_Sin` of `x`.
fn math(c: &mut Cpu, f: u32, x: FpuF32) -> R<FpuF32> {
    c.f[12] = x.0;
    gcall(c, f, NO_ARGS)?;
    Ok(FpuF32(c.f[0]))
}

/// `cInput_getValue(input, id)`.
fn input_value(c: &mut Cpu, input: u32, id: u32) -> R<FpuF32> {
    crate::camera::call_input_binding_eval_float(c, input, id)?;
    Ok(FpuF32(c.f[0]))
}

/// A gcc 2.9x vtable slot of the object `obj` (vtable pointer at `obj + vtoff`): the method and
/// its adjusted `this`.
fn vslot(c: &mut Cpu, obj: u32, vtoff: u32, slot: u32) -> (u32, u32) {
    let vt = rd32(c, obj.wrapping_add(vtoff));
    let at = vt.wrapping_add(slot * 8);
    let delta = c.lh(at) as u32;
    let f = rd32(c, at.wrapping_add(4));
    (f, obj.wrapping_add(delta))
}

/// A virtual method of the rig that returns a vector through a hidden pointer: `f(out, this)`
/// (`out` a lent quadword).
fn rig_vector(c: &mut Cpu, rig: u32, slot: u32) -> R<V4> {
    let (f, this) = vslot(c, rig, 0, slot);
    lend(c, 0x10, |c, out| -> R<V4> {
        gcall(c, f, [out, this])?;
        Ok(rdq(c, out))
    })
}

/// Whether the camera target's rider (virtual method 7 of the object at `+0x6c0` of the target's
/// owner) is `id`: the old bodies compare the whole 64-bit `v0` with the 64-bit id.
fn rider_is(c: &mut Cpu, this: u32, id: u64) -> R<bool> {
    let rig = read_chase(c, this, |a| a.target);
    let owner = rd32(c, rig + RIG_OWNER);
    gvcall(c, owner + OWNER_RIDER, 0, SLOT_RIDER_INDEX, &NO_ARGS)?;
    Ok(c.g[V0][0] == id)
}

/// `ChaseCameraAlgorithm_ResetForRider(this, id)` with the id passed as the 64-bit value.
fn algorithm_reset_for_rider(c: &mut Cpu, this: u32, id: u64) -> R<()> {
    icall(
        c,
        ALGORITHM_RESET_FOR_RIDER,
        &Args::whole(&[sx(this), id, 0, 0]),
    )?;
    Ok(())
}

// --- The rider camera target's getters. -------------------------------------------------------

/// `float RiderCameraTarget_GetSteer(target)` (0x15f640): the rider's `+0x1f0`.
pub fn rider_camera_target_get_steer(c: &mut Cpu, target: u32) -> FpuF32 {
    let rider = target_rider(c, target);
    FpuF32::from_f32(read_rider(c, rider, |x| x.slewed[0].cur))
}

/// `void* RiderCameraTarget_GetHandplantData0(target)` (0x15f680): the address
/// `*(rider + 0x77c) + 0x130`.
pub fn rider_camera_target_get_handplant_data0(c: &mut Cpu, target: u32) -> u32 {
    let rider = target_rider(c, target);
    read_rider(c, rider, |x| x.rider_handler).wrapping_add(0x130)
}

/// `void* RiderCameraTarget_GetHandplantData1(target)` (0x15f690): the address
/// `*(rider + 0x77c) + 0x140`.
pub fn rider_camera_target_get_handplant_data1(c: &mut Cpu, target: u32) -> u32 {
    let rider = target_rider(c, target);
    read_rider(c, rider, |x| x.rider_handler).wrapping_add(0x140)
}

/// `float RiderCameraTarget_GetAirTime(target)` (0x15f6a0): the surface state's `+0x98` timer.
pub fn rider_camera_target_get_air_time(c: &mut Cpu, target: u32) -> FpuF32 {
    let rider = target_rider(c, target);
    let state = read_rider(c, rider, |x| x.air_predictor);
    read_air_predictor(c, state, |x| FpuF32::from_f32(x.total_air_time))
}

/// `void* RiderCameraTarget_GetJumpOrigin(target)` (0x15f6e0): the address of the surface
/// state's `+0x40` vector.
pub fn rider_camera_target_get_jump_origin(c: &mut Cpu, target: u32) -> u32 {
    let rider = target_rider(c, target);
    read_rider(c, rider, |x| x.air_predictor).wrapping_add(0x40)
}

/// `void* RiderCameraTarget_GetJumpDir(target)` (0x15f6f0): the address of the rider's `+0x3c0`
/// vector.
pub fn rider_camera_target_get_jump_dir(c: &mut Cpu, target: u32) -> u32 {
    target_rider(c, target).wrapping_add(0x3c0)
}

/// `float RiderCameraTarget_GetBoost(target)` (0x15f700): the rider's `+0x2fc`.
pub fn rider_camera_target_get_boost(c: &mut Cpu, target: u32) -> FpuF32 {
    let rider = target_rider(c, target);
    FpuF32::from_f32(read_rider(c, rider, |x| x.boost_strength))
}

/// `float RiderCameraTarget_GetSlopeTerm(target)` (0x15f710): the rider's `+0x220`.
pub fn rider_camera_target_get_slope_term(c: &mut Cpu, target: u32) -> FpuF32 {
    let rider = target_rider(c, target);
    FpuF32::from_f32(read_rider(c, rider, |x| x.slewed[4].cur))
}

// --- The fixed direction and the manual cameras. ----------------------------------------------

/// `void ChaseCameraAlgorithm_ApplyFixedDirection(this, float ang)` (0x165540): when the
/// horizontal part of the eye-to-target offset (`target - eye`, z left out) is longer than zero,
/// the eye is put on the circle around the camera target at the fixed height: the side axis
/// scaled by that length with its z replaced by the offset's z, turned by the quaternion
/// `(sin(ang / 2) * up, cos(ang / 2))` (`v + 2 w (q x v) + 2 q x (q x v)`) and subtracted from
/// the target. The look-at verify runs after it either way.
pub fn chase_camera_apply_fixed_direction(c: &mut Cpu, this: u32, ang: FpuF32) -> R<()> {
    let (target, eye) = read_chase(c, this, |a| (vq(a.target_pos), vq(a.position)));
    let off = vsub(target, eye);
    let axis = rdq(c, WORLD_SIDE);
    let flat = [off[0], off[1], VuF32::ZERO, off[3]];
    let len = vlength(flat);
    if FpuF32::ZERO.lt(fp(len)) {
        // The axis scaled by the length, with the offset's z (raw bits) in place of its z.
        let q1 = [axis[0] * len, axis[1] * len, off[2], axis[3] * len];
        let half = ang * fc(0.5);
        let (sin, cos) = sin_cos(c, half)?;
        let rx = rdf(c, WORLD_UP);
        let ry = rdf(c, WORLD_UP + 4);
        let rz = rdf(c, WORLD_UP + 8);
        let q = [vu(sin * rx), vu(sin * ry), vu(sin * rz), vu(cos)];
        let c1 = cross3(&q, &q1);
        let c2 = cross3(&q, &[c1[0], c1[1], c1[2], VuF32::ZERO]);
        let one = VuF32::ONE;
        let r: V4 = std::array::from_fn(|i| {
            if i == 3 {
                return VuF32::ZERO;
            }
            let acc = q1[i] * one;
            let acc = VuF32::madd(acc, c1[i], q[3]);
            let acc = VuF32::madd(acc, c1[i], q[3]);
            let acc = VuF32::madd(acc, c2[i], one);
            VuF32::madd(acc, c2[i], one)
        });
        let eye = uq(vsub(target, r));
        with_chase(c, this, |a| a.position = eye);
    }
    crate::chase_view::call_check_distance(c, this)?;
    Ok(())
}

/// The axis-angle rotation matrix the free camera builds from `fSinCos`: row 0 is
/// `(t x x + cos, t y x - s z, t z x + s y)`, row 1 `(t x y + s z, t y y + cos, t z y - s x)`,
/// row 2 `(t x z - s y, t y z + s x, t z z + cos)`, row 3 `(0, 0, 0, 1)` with `t = 1 - cos`; the
/// w lanes are zero.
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

/// The rows of `m` transformed by every row of `rot` (the matrix product the old body builds with
/// `mula` / `madda` / `madd`).
fn rotate_matrix(m: &[V4; 4], rot: &[V4; 4]) -> [V4; 4] {
    [
        vecmat(m, rot[0]),
        vecmat(m, rot[1]),
        vecmat(m, rot[2]),
        vecmat(m, rot[3]),
    ]
}

/// `tPose* ManualCamAlgoBase_GetView(tPose* out, const ManualCamAlgoBase* src)` (0x15f9b8): the
/// free camera's pose. The identity matrix (`0x4ff1a0`) is translated by `src->Position` (+0x20),
/// rotated by `-src->Pitch` (+0x30) about the axis at `0x4ff150` and by `src->Heading` (+0x34)
/// about the axis at `0x4ff160`, and converted to `out` with `Mat4_ToPosQuat`. Returns `out`.
pub fn manual_cam_algo_base_get_view(c: &mut Cpu, out: u32, src: u32) -> R<u32> {
    let mut m = [
        rdq(c, IDENTITY),
        rdq(c, IDENTITY + 0x10),
        rdq(c, IDENTITY + 0x20),
        rdq(c, IDENTITY + 0x30),
    ];
    let pos = rdq(c, src + MC_POS);
    let moved = vecmat(&m, pos);
    m[3] = moved;
    // The rotation about the pitch axis by `-pitch`.
    let pitch = rdf(c, src + MC_PITCH);
    let (sin, cos) = sin_cos(c, -pitch)?;
    let ax = rdf(c, PITCH_AXIS);
    let ay = rdf(c, PITCH_AXIS + 4);
    let az = rdf(c, PITCH_AXIS + 8);
    m = rotate_matrix(&m, &rotation_matrix(sin, cos, ax, ay, az));
    // The rotation about world up by the heading.
    let heading = rdf(c, src + MC_HEADING);
    let (sin, cos) = sin_cos(c, heading)?;
    let ax = rdf(c, WORLD_UP);
    let ay = rdf(c, WORLD_UP + 4);
    let az = rdf(c, WORLD_UP + 8);
    m = rotate_matrix(&m, &rotation_matrix(sin, cos, ax, ay, az));
    // The matrix goes to the conversion by address: lent guest memory.
    lend(c, 0x40, |c, buf| -> R<()> {
        for (i, row) in m.iter().enumerate() {
            wrq(c, buf + 0x10 * i as u32, *row);
        }
        ssx3_game_bx::matrix_math::call_to_pos_quat(c, out, buf)?;
        Ok(())
    })?;
    Ok(out)
}

/// `void ManualCamAlgo_Update(ManualCamAlgo* this)` (0x15fd50): the free-fly debug camera. Reads
/// the first camera's pad (`cInput_getValue`: 0x34 speed, 0x31 / 0x30 look, 0x32 / 0x33 move),
/// turns pitch (+0x30, clamped to the `gp - 0x6c3c` .. `gp - 0x6c38` range) and heading (+0x34,
/// wrapped to a turn) by `max(speed, 2) * look * k` and moves the position (+0x20) along the look
/// direction and its right vector by `speed * move * 25`.
pub fn manual_cam_algo_update(c: &mut Cpu, this: u32) -> R<()> {
    let app = rd32(c, SSX_APP);
    let game = rd32(c, app + APP_GAME);
    let cams = c.read_object::<GameModule, _>(game, |g| g.view_man);
    let cam = view_camera(c, cams, 0);
    let controller = c.read_object::<GameCamera, _>(cam, |g| g.manual_controller);
    let input = rd32(c, controller + CONTROLLER_INPUT);
    let speed = input_value(c, input, 0x34)?;
    let look_y = input_value(c, input, 0x31)?;
    let look_x = input_value(c, input, 0x30)?;
    let move_fwd = input_value(c, input, 0x32)?;
    let move_side = input_value(c, input, 0x33)?;
    let k5 = lit(c, 0x6c44);
    let two = FpuF32(0x4000_0000);
    let k6 = lit(c, 0x6c40);
    let boost = speed.max(two);
    let turn = look_y * k5;
    let turn = boost * turn;
    let turn = turn * k6;
    let pitch = rdf(c, this + MC_PITCH) + turn;
    let lo = lit(c, 0x6c3c);
    let hi = lit(c, 0x6c38);
    let pitch = if lo.le(pitch) { pitch.min(hi) } else { lo };
    // The heading, wrapped to a turn: minus the whole turns (floor of heading * the inverse turn)
    // times the turn.
    let turn = look_x * k5;
    let turn = boost * turn;
    let turn = turn * k6;
    let heading = rdf(c, this + MC_HEADING) + turn;
    let scaled = heading * lit(c, 0x6c34);
    let mut whole = FpuF32::from_i32(scaled.to_i32());
    if scaled.lt(whole) {
        whole = whole - FpuF32::ONE;
    }
    let heading = heading - whole * lit(c, 0x6c30);
    // The look direction and its right vector.
    let cos_p = math(c, MATH_COS, pitch)?;
    let cos_h = math(c, MATH_COS, heading)?;
    let dir_x = cos_p * cos_h;
    let cos_p = math(c, MATH_COS, pitch)?;
    let sin_h = math(c, MATH_SIN, heading)?;
    let dir_y = cos_p * sin_h;
    let dir_z = math(c, MATH_SIN, pitch)?;
    let dir = [vu(dir_x), vu(dir_y), vu(dir_z), VuF32::ZERO];
    let sin_h = math(c, MATH_SIN, heading)?;
    let cos_h = math(c, MATH_COS, heading)?;
    let right = [vu(sin_h), vu(-cos_h), VuF32::ZERO, VuF32::ZERO];
    let pos = rdq(c, this + MC_POS);
    let fwd = speed * (move_fwd * fc(25.0));
    let pos = vadd(pos, vscale(dir, vu(fwd)));
    let side = speed * (move_side * fc(-25.0));
    let pos = vadd(pos, vscale(right, vu(side)));
    wrf(c, this + MC_PITCH, pitch);
    wrf(c, this + MC_HEADING, heading);
    wrq(c, this + MC_POS, pos);
    Ok(())
}

/// `void ManualChaseCameraAlgorithm_Update(this)` (0x1604b8): the debug orbit camera. Gathers
/// the rider state, reads the controlling pad's three analog inputs (0xbe, 0xbf, 0xc0), and
/// integrates them (squared, times a constant) into the globals heading (wrapped to a turn),
/// pitch (clamped to `0 ..` the constant at `gp - 0x6bec`) and distance (scaled by one plus the
/// third input times a constant, clamped to 150 .. the constant at `gp - 0x6be8`). Stores pitch
/// and heading at +0x54 / +0x50, the target (the gathered position) at +0x20 and the eye at +0x40
/// (target minus the unit look direction times the distance).
pub fn manual_chase_camera_algorithm_update(c: &mut Cpu, this: u32) -> R<()> {
    setf!(
        c,
        [
            (12, lit(c, 0x6c18)),
            (13, lit(c, 0x6c14)),
            (14, lit(c, 0x6c10)),
            (15, lit(c, 0x6c0c)),
            (16, lit(c, 0x6c08)),
            (17, lit(c, 0x6c04)),
            (18, lit(c, 0x6c00)),
            (19, lit(c, 0x6bfc)),
        ],
    );
    let target = gather(c, this, |c, info| rdq(c, info + 0x10))?;
    let app = rd32(c, SSX_APP);
    let game = rd32(c, app + APP_GAME);
    let replay = c.read_object::<GameModule, _>(game, |g| g.replay);
    let index = read_replay(c, replay, |r| r.pad_num);
    let input = rd32(c, app.wrapping_add(index << 2).wrapping_add(APP_PADS));
    let turn_x = input_value(c, input, 0xbe)?;
    let tilt = input_value(c, input, 0xbf)?;
    let zoom = input_value(c, input, 0xc0)?;
    // Squared (sign kept) inputs.
    let turn_x = turn_x * turn_x.abs();
    let k_turn = lit(c, 0x6bf8);
    let zoom = -zoom;
    let tilt = tilt * tilt.abs();
    let zoom = zoom * zoom.abs();
    let turn_x = turn_x * k_turn;
    let full = lit(c, 0x6bf4);
    let heading = rdf(c, G_HEADING) + turn_x;
    wrf(c, G_HEADING, heading);
    if full.lt(heading) {
        wrf(c, G_HEADING, heading - full);
    } else if heading.lt(FpuF32::ZERO) {
        wrf(c, G_HEADING, heading + full);
    }
    // Pitch.
    let k_tilt = lit(c, 0x6bf0);
    let max_pitch = lit(c, 0x6bec);
    let pitch = rdf(c, G_PITCH) + tilt * k_tilt;
    wrf(c, G_PITCH, pitch);
    let pitch = if FpuF32::ZERO.le(pitch) {
        pitch.min(max_pitch)
    } else {
        FpuF32::ZERO
    };
    let heading = rdf(c, G_HEADING);
    wrf(c, G_PITCH, pitch);
    with_chase(c, this, |a| {
        a.pitch = pitch.0;
        a.heading = heading.0;
    });
    let dir = lend(c, 0x10, |c, out| -> R<V4> {
        crate::camera::call_chase_camera_algorithm_rotate_by_pitch(c, this, out)?;
        Ok(rdq(c, out))
    })?;
    // The unit look direction, and the distance.
    let growth = zoom * k_tilt;
    let q = VuF32::div(VuF32::ONE, vlength(dir));
    let dir = vscale(dir, q);
    let max_distance = lit(c, 0x6be8);
    let growth = growth + FpuF32::ONE;
    let distance = rdf(c, G_DISTANCE) * growth;
    let min_distance = FpuF32(0x4316_0000);
    let distance = if min_distance.le(distance) {
        distance.min(max_distance)
    } else {
        min_distance
    };
    with_chase(c, this, |a| a.target_pos = uq(target));
    wrf(c, G_DISTANCE, distance);
    let back = vscale(dir, vu(distance));
    let eye = uq(vsub(target, back));
    with_chase(c, this, |a| a.position = eye);
    Ok(())
}

/// `void ManualChaseCameraAlgorithm_ResetForRider(this, int64 id)` (0x1606d8): when the camera's
/// rider is `id`, reset the chase algorithm for it, initialise it with 100.0 / 100.0 (`f12`,
/// `f13`) and notify the algorithm (virtual method 5 of its own vtable).
pub fn manual_chase_camera_algorithm_reset_for_rider(c: &mut Cpu, this: u32, id: u64) -> R<()> {
    if rider_is(c, this, id)? {
        algorithm_reset_for_rider(c, this, id)?;
        crate::chase_view::call_init_from_rider(c, this, 0x42c8_0000, 0x42c8_0000)?;
        gvcall(c, this, CA_VTABLE, SLOT_NOTIFY, &NO_ARGS)?;
    }
    Ok(())
}

// --- The idle and lazy chase cameras. ----------------------------------------------------------

/// `void IdleChaseCameraAlgorithm_Update(this)` (0x161728): gathers the rider state, puts the
/// look-at target (+0x20) 13.5 (`gp - 0x6b3c`) above the owner's position (rig method 1) and,
/// when the eye (+0x40) is not on it, sets the field of view (+0x0) to `min(k / distance, 1) *
/// k2`.
pub fn idle_chase_camera_algorithm_update(c: &mut Cpu, this: u32) -> R<()> {
    setf!(
        c,
        [
            (12, lit(c, 0x6b5c)),
            (13, lit(c, 0x6b58)),
            (14, lit(c, 0x6b54)),
            (15, lit(c, 0x6b50)),
            (16, lit(c, 0x6b4c)),
            (17, lit(c, 0x6b48)),
            (18, lit(c, 0x6b44)),
            (19, lit(c, 0x6b40)),
        ],
    );
    gather(c, this, |_, _| ())?;
    let rig = read_chase(c, this, |a| a.target);
    let pos = rig_vector(c, rig, SLOT_POSITION)?;
    let lift = lit(c, 0x6b3c);
    let up = rdq(c, WORLD_UP);
    let target = vadd(pos, vscale(up, vu(lift)));
    let eye = with_chase(c, this, |a| {
        a.target_pos = uq(target);
        vq(a.position)
    });
    let len = fp(vlength(vsub(target, eye)));
    if FpuF32::ZERO.lt(len) {
        let k = lit(c, 0x6b38);
        let ratio = k.div(len);
        let ratio = ratio.min(FpuF32::ONE);
        let k2 = lit(c, 0x6b34);
        let fov = ratio * k2;
        with_chase(c, this, |a| a.fov = fov.0);
    }
    Ok(())
}

/// `void IdleChaseCameraAlgorithm_ResetForRider(this, int64 id)` (0x161848): if `id` is the AI
/// index of the rider this camera follows, puts the eye (+0x40) at the owner's position plus
/// 100.05 (`gp - 0x6b30`) along world up plus the side axis, runs
/// `ChaseCameraAlgorithm_ResetForRider`, then `ChaseCameraAlgorithm_InitFromRider(this, 559.74,
/// 300)` and the algorithm's method 5.
pub fn idle_chase_camera_algorithm_reset_for_rider(c: &mut Cpu, this: u32, id: u64) -> R<()> {
    if rider_is(c, this, id)? {
        let rig = read_chase(c, this, |a| a.target);
        let pos = rig_vector(c, rig, SLOT_POSITION)?;
        let lift = lit(c, 0x6b30);
        let up = rdq(c, WORLD_UP);
        let raised = vadd(pos, vscale(up, vu(lift)));
        let side = rdq(c, WORLD_SIDE);
        let eye = vadd(raised, side);
        with_chase(c, this, |a| a.position = uq(eye));
        algorithm_reset_for_rider(c, this, id)?;
        c.f[12] = lit(c, 0x6b2c).0;
        crate::chase_view::call_init_from_rider(c, this, c.f[12], 0x4396_0000)?;
        gvcall(c, this, CA_VTABLE, SLOT_NOTIFY, &NO_ARGS)?;
    }
    Ok(())
}

/// `void LazyChaseCameraAlgorithm_Update(this)` (0x168338): gathers the rider state, puts the
/// target (+0x20) 2.36 (`gp - 0x6754`) above the gathered position (`info + 0x10`) and, when the
/// eye (+0x40) is off the target, moves it: `offset = target - eye`, `wanted = target - offset *
/// 180.19 / len`, `blend` ramps 0 to 1 over len 188.07..775.46, and the eye becomes `eye * k +
/// wanted * (1 - k)` with `k = (1 - blend) * 0.9917 + blend * 0.8601`.
pub fn lazy_chase_camera_algorithm_update(c: &mut Cpu, this: u32) -> R<()> {
    setf!(
        c,
        [
            (12, lit(c, 0x6774)),
            (13, lit(c, 0x6770)),
            (14, lit(c, 0x676c)),
            (15, lit(c, 0x6768)),
            (16, lit(c, 0x6764)),
            (17, lit(c, 0x6760)),
            (18, lit(c, 0x675c)),
            (19, lit(c, 0x6758)),
        ],
    );
    let gathered = gather(c, this, |c, info| rdq(c, info + 0x10))?;
    let lift = lit(c, 0x6754);
    let up = rdq(c, WORLD_UP);
    let target = vadd(gathered, vscale(up, vu(lift)));
    let eye = with_chase(c, this, |a| {
        a.target_pos = uq(target);
        vq(a.position)
    });
    let offset = vsub(target, eye);
    let len = fp(vlength(offset));
    if FpuF32::ZERO.lt(len) {
        let near = lit(c, 0x6750);
        let min_len = lit(c, 0x674c);
        let ratio = near.div(len);
        let offset = vscale(offset, vu(ratio));
        let wanted = vsub(target, offset);
        let blend = if !min_len.le(len) {
            FpuF32::ZERO
        } else {
            let max_len = lit(c, 0x6748);
            if !len.le(max_len) {
                FpuF32::ONE
            } else {
                let span = len - min_len;
                span.div(lit(c, 0x6744))
            }
        };
        let k_near = lit(c, 0x6740);
        let k_far = lit(c, 0x673c);
        let k = (FpuF32::ONE - blend) * k_near + blend * k_far;
        let kept = vscale(eye, vu(k));
        let rest = FpuF32::ONE - k;
        let moved = vscale(wanted, vu(rest));
        let eye = uq(vadd(kept, moved));
        with_chase(c, this, |a| a.position = eye);
    }
    Ok(())
}

/// `void LazyChaseCameraAlgorithm_ResetForRider(this, int64 id)` (0x168508): if `id` is the AI
/// index of the rider this camera follows, puts the eye (+0x40) at the owner's position plus 100
/// along world up minus 200 along its front vector (rig methods 1 and 4), runs
/// `ChaseCameraAlgorithm_ResetForRider`, then `ChaseCameraAlgorithm_InitFromRider(this, 100,
/// 100)` and the algorithm's method 5.
pub fn lazy_chase_camera_algorithm_reset_for_rider(c: &mut Cpu, this: u32, id: u64) -> R<()> {
    if rider_is(c, this, id)? {
        let hundred = FpuF32(0x42c8_0000);
        let rig = read_chase(c, this, |a| a.target);
        let pos = rig_vector(c, rig, SLOT_POSITION)?;
        let up = rdq(c, WORLD_UP);
        let raised = vadd(pos, vscale(up, vu(hundred)));
        let rig = read_chase(c, this, |a| a.target);
        let front = rig_vector(c, rig, SLOT_FRONT)?;
        let back = vscale(front, vu(FpuF32(0x4348_0000)));
        let eye = vsub(raised, back);
        with_chase(c, this, |a| a.position = uq(eye));
        algorithm_reset_for_rider(c, this, id)?;
        crate::chase_view::call_init_from_rider(c, this, hundred.0, hundred.0)?;
        gvcall(c, this, CA_VTABLE, SLOT_NOTIFY, &NO_ARGS)?;
    }
    Ok(())
}

// --- The look-back and mid chase cameras. ------------------------------------------------------

/// `void LookBackChaseCameraAlgorithm_Update(this)` (0x1686d0): gathers the rider state and runs
/// the chase passes (half-pipe set-up, target, direction, follow distance, drop with speed, fov
/// with speed, late target, slow-speed hold, lateral shift) with this camera's tuning, then
/// pushes the eye (+0x40) back along the eye-to-target line by `gp - 0x66d8` and slides the
/// target (+0x20) to the point of that line closest to the owner's position (rig method 1).
pub fn look_back_chase_camera_algorithm_update(c: &mut Cpu, this: u32) -> R<()> {
    lend(c, SETUP_BYTES, |c, info| -> R<()> {
        let zero = FpuF32::ZERO;
        setf!(
            c,
            [
                (12, lit(c, 0x6734)),
                (13, lit(c, 0x6730)),
                (14, lit(c, 0x672c)),
                (15, lit(c, 0x6728)),
                (16, lit(c, 0x6724)),
                (17, lit(c, 0x6720)),
                (18, lit(c, 0x671c)),
                (19, lit(c, 0x6738)),
            ],
        );
        gcall(c, GATHER_RIDER_STATE, [this, info])?;
        crate::chase_transitions::call_update_air_transitions(c, this, info)?;
        crate::camera_fields::call_set_look_at_from_rider(c, this, info)?;
        crate::camera::call_chase_camera_update_chase_heading(c, this, info)?;
        setf!(
            c,
            [
                (12, lit(c, 0x6710)),
                (13, zero),
                (14, lit(c, 0x670c)),
                (15, zero),
                (16, lit(c, 0x6708)),
                (17, lit(c, 0x6718)),
                (18, lit(c, 0x6714)),
            ],
        );
        gcall(c, 0x0016_3010, [this, info])?;
        setf!(
            c,
            [
                (12, zero),
                (13, lit(c, 0x6700)),
                (14, zero),
                (15, zero),
                (16, lit(c, 0x6704)),
            ],
        );
        gcall(c, 0x0016_3270, [this, info])?;
        setf!(
            c,
            [
                (12, zero),
                (13, lit(c, 0x66fc)),
                (14, FpuF32::ONE),
                (15, lit(c, 0x66f8)),
            ],
        );
        crate::chase_distance::call_apply_fov(c, this, info, c.f[12], c.f[13], c.f[14], c.f[15])?;
        setf!(
            c,
            [
                (12, lit(c, 0x66ec)),
                (13, lit(c, 0x66e8)),
                (14, lit(c, 0x66e4)),
                (15, lit(c, 0x66f4)),
                (16, lit(c, 0x66f0)),
            ],
        );
        gcall(c, 0x0016_2b90, [this, info])?;
        setf!(
            c,
            [
                (12, FpuF32(0x4170_0000)),
                (13, FpuF32(0x3fc0_0000)),
                (14, FpuF32(0x3fc0_0000)),
            ],
        );
        crate::chase_holds::call_apply_low_speed_hold(c, this, info, c.f[12], c.f[13], c.f[14])?;
        setf!(c, [(12, lit(c, 0x66e0)), (13, lit(c, 0x66dc))]);
        gcall(c, 0x0016_3158, [this, info])?;
        // Push the eye back along the eye-to-target line.
        let (target, eye) = read_chase(c, this, |a| (vq(a.target_pos), vq(a.position)));
        let line = vsub(target, eye);
        let push = lit(c, 0x66d8);
        let len = fp(vlength(line));
        let ratio = (len + push).div(len);
        let line = vscale(line, vu(ratio));
        let new_eye = vadd(eye, line);
        let rig = read_chase(c, this, |a| a.target);
        let pos = rig_vector(c, rig, SLOT_POSITION)?;
        let to_owner = vsub(pos, new_eye);
        // The target: the point of the line closest to the owner.
        let along = fp(vdot(line, line));
        let proj = fp(vdot(to_owner, line));
        let t = proj.div(along);
        let new_target = vadd(vscale(line, vu(t)), new_eye);
        with_chase(c, this, |a| {
            a.target_pos = uq(new_target);
            a.position = uq(new_eye);
        });
        Ok(())
    })
}

/// `void MidRightChaseCameraAlgorithm_Update(this)` (0x168a70): gathers the rider state and runs
/// the chase passes (handplant blend, half-pipe set-up, target, direction, follow distance, drop
/// with speed, fov with speed, handplant, late target, air cam, half-pipe cam, rail cam, view
/// cam, slow-speed hold, lateral shift) with this camera's tuning constants.
pub fn mid_right_chase_camera_algorithm_update(c: &mut Cpu, this: u32) -> R<()> {
    lend(c, SETUP_BYTES, |c, info| -> R<()> {
        let zero = FpuF32::ZERO;
        setf!(
            c,
            [
                (12, lit(c, 0x66b8)),
                (13, lit(c, 0x66b4)),
                (14, lit(c, 0x66b0)),
                (15, lit(c, 0x66ac)),
                (16, lit(c, 0x66a8)),
                (17, lit(c, 0x66a4)),
                (18, lit(c, 0x66a0)),
                (19, lit(c, 0x66bc)),
            ],
        );
        gcall(c, GATHER_RIDER_STATE, [this, info])?;
        crate::chase_transitions::call_update_handplant_fade(c, this, info)?;
        crate::chase_transitions::call_update_air_transitions(c, this, info)?;
        crate::camera_fields::call_set_look_at_from_rider(c, this, info)?;
        crate::camera::call_chase_camera_update_chase_heading(c, this, info)?;
        setf!(
            c,
            [
                (12, lit(c, 0x6690)),
                (13, lit(c, 0x668c)),
                (14, lit(c, 0x6688)),
                (15, lit(c, 0x6684)),
                (16, lit(c, 0x6680)),
                (17, lit(c, 0x6698)),
                (18, lit(c, 0x6694)),
            ],
        );
        gcall(c, 0x0016_3010, [this, info])?;
        setf!(
            c,
            [
                (12, lit(c, 0x6678)),
                (13, lit(c, 0x6674)),
                (14, lit(c, 0x6670)),
                (15, lit(c, 0x666c)),
                (16, lit(c, 0x667c)),
            ],
        );
        gcall(c, 0x0016_3270, [this, info])?;
        setf!(
            c,
            [
                (12, zero),
                (13, lit(c, 0x6668)),
                (14, FpuF32::ONE),
                (15, lit(c, 0x6664)),
            ],
        );
        crate::chase_distance::call_apply_fov(c, this, info, c.f[12], c.f[13], c.f[14], c.f[15])?;
        setf!(
            c,
            [
                (12, lit(c, 0x6658)),
                (13, lit(c, 0x6654)),
                (14, lit(c, 0x6650)),
                (15, lit(c, 0x664c)),
                (16, zero),
                (17, lit(c, 0x669c)),
                (18, lit(c, 0x6660)),
                (19, lit(c, 0x665c)),
            ],
        );
        gcall(c, 0x0016_3450, [this, info])?;
        setf!(
            c,
            [
                (12, lit(c, 0x6644)),
                (13, lit(c, 0x6640)),
                (14, lit(c, 0x663c)),
                (15, lit(c, 0x6638)),
                (16, lit(c, 0x6648)),
            ],
        );
        gcall(c, 0x0016_2b90, [this, info])?;
        setf!(
            c,
            [
                (12, lit(c, 0x6628)),
                (13, lit(c, 0x662c)),
                (14, lit(c, 0x6634)),
                (15, lit(c, 0x6630)),
            ],
        );
        crate::camera::call_chase_camera_algorithm_apply_jump_curves(
            c, this, info, c.f[12], c.f[13], c.f[14], c.f[15],
        )?;
        setf!(c, [(12, lit(c, 0x6624))]);
        crate::camera_7::call_chase_camera_algorithm_apply_air_swing(c, this, info, c.f[12])?;
        setf!(c, [(12, lit(c, 0x6620)), (13, lit(c, 0x661c))]);
        crate::chase_holds::call_apply_rail_align(c, this, info, c.f[12], c.f[13])?;
        setf!(
            c,
            [
                (12, FpuF32(0x4416_0000)),
                (13, FpuF32(0x4396_0000)),
                (14, FpuF32(0x42c8_0000)),
                (15, lit(c, 0x669c)),
            ],
        );
        gcall(c, 0x0016_41c0, [this, info])?;
        setf!(
            c,
            [
                (12, FpuF32(0x4170_0000)),
                (13, FpuF32(0x3fc0_0000)),
                (14, FpuF32(0x3fc0_0000)),
            ],
        );
        crate::chase_holds::call_apply_low_speed_hold(c, this, info, c.f[12], c.f[13], c.f[14])?;
        setf!(c, [(12, lit(c, 0x6618)), (13, lit(c, 0x6614))]);
        gcall(c, 0x0016_3158, [this, info])?;
        Ok(())
    })
}

/// `void MidLeftChaseCameraAlgorithm_Update(this)` (0x168d80): the same chase passes as the
/// right one, with the left camera's constants.
pub fn mid_left_chase_camera_algorithm_update(c: &mut Cpu, this: u32) -> R<()> {
    lend(c, SETUP_BYTES, |c, info| -> R<()> {
        let zero = FpuF32::ZERO;
        setf!(
            c,
            [
                (12, lit(c, 0x65f4)),
                (13, lit(c, 0x65f0)),
                (14, lit(c, 0x65ec)),
                (15, lit(c, 0x65e8)),
                (16, lit(c, 0x65e4)),
                (17, lit(c, 0x65e0)),
                (18, lit(c, 0x65dc)),
                (19, lit(c, 0x65f8)),
            ],
        );
        gcall(c, GATHER_RIDER_STATE, [this, info])?;
        crate::chase_transitions::call_update_handplant_fade(c, this, info)?;
        crate::chase_transitions::call_update_air_transitions(c, this, info)?;
        crate::camera_fields::call_set_look_at_from_rider(c, this, info)?;
        crate::camera::call_chase_camera_update_chase_heading(c, this, info)?;
        setf!(
            c,
            [
                (12, lit(c, 0x65cc)),
                (13, lit(c, 0x65c8)),
                (14, lit(c, 0x65c4)),
                (15, lit(c, 0x65c0)),
                (16, lit(c, 0x65bc)),
                (17, lit(c, 0x65d4)),
                (18, lit(c, 0x65d0)),
            ],
        );
        gcall(c, 0x0016_3010, [this, info])?;
        setf!(
            c,
            [
                (12, lit(c, 0x65b4)),
                (13, lit(c, 0x65b0)),
                (14, lit(c, 0x65ac)),
                (15, lit(c, 0x65a8)),
                (16, lit(c, 0x65b8)),
            ],
        );
        gcall(c, 0x0016_3270, [this, info])?;
        setf!(
            c,
            [
                (12, zero),
                (13, lit(c, 0x65a4)),
                (14, FpuF32::ONE),
                (15, lit(c, 0x65a0)),
            ],
        );
        crate::chase_distance::call_apply_fov(c, this, info, c.f[12], c.f[13], c.f[14], c.f[15])?;
        setf!(
            c,
            [
                (12, lit(c, 0x6594)),
                (13, lit(c, 0x6590)),
                (14, lit(c, 0x658c)),
                (15, lit(c, 0x6588)),
                (16, zero),
                (17, lit(c, 0x65d8)),
                (18, lit(c, 0x659c)),
                (19, lit(c, 0x6598)),
            ],
        );
        gcall(c, 0x0016_3450, [this, info])?;
        setf!(
            c,
            [
                (12, lit(c, 0x6580)),
                (13, lit(c, 0x657c)),
                (14, lit(c, 0x6578)),
                (15, lit(c, 0x6574)),
                (16, lit(c, 0x6584)),
            ],
        );
        gcall(c, 0x0016_2b90, [this, info])?;
        setf!(
            c,
            [
                (12, lit(c, 0x6564)),
                (13, lit(c, 0x6568)),
                (14, lit(c, 0x6570)),
                (15, lit(c, 0x656c)),
            ],
        );
        crate::camera::call_chase_camera_algorithm_apply_jump_curves(
            c, this, info, c.f[12], c.f[13], c.f[14], c.f[15],
        )?;
        setf!(c, [(12, lit(c, 0x6560))]);
        crate::camera_7::call_chase_camera_algorithm_apply_air_swing(c, this, info, c.f[12])?;
        setf!(c, [(12, lit(c, 0x655c)), (13, lit(c, 0x6558))]);
        crate::chase_holds::call_apply_rail_align(c, this, info, c.f[12], c.f[13])?;
        setf!(
            c,
            [
                (12, FpuF32(0x4416_0000)),
                (13, FpuF32(0x4396_0000)),
                (14, FpuF32(0x42c8_0000)),
                (15, lit(c, 0x65d8)),
            ],
        );
        gcall(c, 0x0016_41c0, [this, info])?;
        setf!(
            c,
            [
                (12, FpuF32(0x4170_0000)),
                (13, FpuF32(0x3fc0_0000)),
                (14, FpuF32(0x3fc0_0000)),
            ],
        );
        crate::chase_holds::call_apply_low_speed_hold(c, this, info, c.f[12], c.f[13], c.f[14])?;
        setf!(c, [(12, lit(c, 0x6554)), (13, lit(c, 0x6550))]);
        gcall(c, 0x0016_3158, [this, info])?;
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

fn a_chase_camera_apply_fixed_direction(c: &mut Cpu) {
    adapt(c, e_chase_camera_apply_fixed_direction)
}

fn e_chase_camera_apply_fixed_direction(c: &mut Cpu, a: &Args) -> Done {
    let ang = a.f(0);
    chase_camera_apply_fixed_direction(c, a.w(0), ang)?;
    Ok(Out::VOID)
}

fn a_manual_cam_algo_base_get_view(c: &mut Cpu) {
    adapt(c, e_manual_cam_algo_base_get_view)
}

fn e_manual_cam_algo_base_get_view(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(manual_cam_algo_base_get_view(c, a.w(0), a.w(1))?))
}

fn a_manual_cam_algo_update(c: &mut Cpu) {
    adapt(c, e_manual_cam_algo_update)
}

fn e_manual_cam_algo_update(c: &mut Cpu, a: &Args) -> Done {
    manual_cam_algo_update(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_manual_chase_camera_algorithm_update(c: &mut Cpu) {
    adapt(c, e_manual_chase_camera_algorithm_update)
}

fn e_manual_chase_camera_algorithm_update(c: &mut Cpu, a: &Args) -> Done {
    manual_chase_camera_algorithm_update(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_idle_chase_camera_algorithm_update(c: &mut Cpu) {
    adapt(c, e_idle_chase_camera_algorithm_update)
}

fn e_idle_chase_camera_algorithm_update(c: &mut Cpu, a: &Args) -> Done {
    idle_chase_camera_algorithm_update(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_lazy_chase_camera_algorithm_update(c: &mut Cpu) {
    adapt(c, e_lazy_chase_camera_algorithm_update)
}

fn e_lazy_chase_camera_algorithm_update(c: &mut Cpu, a: &Args) -> Done {
    lazy_chase_camera_algorithm_update(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_look_back_chase_camera_algorithm_update(c: &mut Cpu) {
    adapt(c, e_look_back_chase_camera_algorithm_update)
}

fn e_look_back_chase_camera_algorithm_update(c: &mut Cpu, a: &Args) -> Done {
    look_back_chase_camera_algorithm_update(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_mid_right_chase_camera_algorithm_update(c: &mut Cpu) {
    adapt(c, e_mid_right_chase_camera_algorithm_update)
}

fn e_mid_right_chase_camera_algorithm_update(c: &mut Cpu, a: &Args) -> Done {
    mid_right_chase_camera_algorithm_update(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_mid_left_chase_camera_algorithm_update(c: &mut Cpu) {
    adapt(c, e_mid_left_chase_camera_algorithm_update)
}

fn e_mid_left_chase_camera_algorithm_update(c: &mut Cpu, a: &Args) -> Done {
    mid_left_chase_camera_algorithm_update(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_manual_chase_camera_algorithm_reset_for_rider(c: &mut Cpu) {
    adapt(c, e_manual_chase_camera_algorithm_reset_for_rider)
}

fn e_manual_chase_camera_algorithm_reset_for_rider(c: &mut Cpu, a: &Args) -> Done {
    manual_chase_camera_algorithm_reset_for_rider(c, a.w(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_idle_chase_camera_algorithm_reset_for_rider(c: &mut Cpu) {
    adapt(c, e_idle_chase_camera_algorithm_reset_for_rider)
}

fn e_idle_chase_camera_algorithm_reset_for_rider(c: &mut Cpu, a: &Args) -> Done {
    idle_chase_camera_algorithm_reset_for_rider(c, a.w(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_lazy_chase_camera_algorithm_reset_for_rider(c: &mut Cpu) {
    adapt(c, e_lazy_chase_camera_algorithm_reset_for_rider)
}

fn e_lazy_chase_camera_algorithm_reset_for_rider(c: &mut Cpu, a: &Args) -> Done {
    lazy_chase_camera_algorithm_reset_for_rider(c, a.w(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_rider_camera_target_get_steer(c: &mut Cpu) {
    adapt(c, e_rider_camera_target_get_steer)
}

fn e_rider_camera_target_get_steer(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(rider_camera_target_get_steer(c, a.w(0))))
}

fn a_rider_camera_target_get_air_time(c: &mut Cpu) {
    adapt(c, e_rider_camera_target_get_air_time)
}

fn e_rider_camera_target_get_air_time(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(rider_camera_target_get_air_time(c, a.w(0))))
}

fn a_rider_camera_target_get_boost(c: &mut Cpu) {
    adapt(c, e_rider_camera_target_get_boost)
}

fn e_rider_camera_target_get_boost(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(rider_camera_target_get_boost(c, a.w(0))))
}

fn a_rider_camera_target_get_slope_term(c: &mut Cpu) {
    adapt(c, e_rider_camera_target_get_slope_term)
}

fn e_rider_camera_target_get_slope_term(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(rider_camera_target_get_slope_term(c, a.w(0))))
}

fn a_rider_camera_target_get_handplant_data0(c: &mut Cpu) {
    adapt(c, e_rider_camera_target_get_handplant_data0)
}

fn e_rider_camera_target_get_handplant_data0(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_camera_target_get_handplant_data0(
        c,
        a.w(0),
    )))
}

fn a_rider_camera_target_get_handplant_data1(c: &mut Cpu) {
    adapt(c, e_rider_camera_target_get_handplant_data1)
}

fn e_rider_camera_target_get_handplant_data1(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_camera_target_get_handplant_data1(
        c,
        a.w(0),
    )))
}

fn a_rider_camera_target_get_jump_origin(c: &mut Cpu) {
    adapt(c, e_rider_camera_target_get_jump_origin)
}

fn e_rider_camera_target_get_jump_origin(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_camera_target_get_jump_origin(c, a.w(0))))
}

fn a_rider_camera_target_get_jump_dir(c: &mut Cpu) {
    adapt(c, e_rider_camera_target_get_jump_dir)
}

fn e_rider_camera_target_get_jump_dir(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_camera_target_get_jump_dir(c, a.w(0))))
}

/// The replacements of this unit: (address, adapter, name).
/// ChaseCameraAlgorithm_ApplyFixedDirection called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_chase_camera_apply_fixed_direction(
    c: &mut Cpu,
    x0: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00165540;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_chase_camera_apply_fixed_direction)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter_f(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0], [f0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let ang = ssx3_game_base::ps2f::FpuF32(f0);
        let r = chase_camera_apply_fixed_direction(c, x0, ang);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0016_5540,
        a_chase_camera_apply_fixed_direction,
        "ChaseCameraAlgorithm_ApplyFixedDirection",
    ),
    (
        0x0015_f9b8,
        a_manual_cam_algo_base_get_view,
        "ManualCamAlgoBase_GetView",
    ),
    (
        0x0015_fd50,
        a_manual_cam_algo_update,
        "ManualCamAlgo_Update",
    ),
    (
        0x0016_04b8,
        a_manual_chase_camera_algorithm_update,
        "ManualChaseCameraAlgorithm_Update",
    ),
    (
        0x0016_06d8,
        a_manual_chase_camera_algorithm_reset_for_rider,
        "ManualChaseCameraAlgorithm_ResetForRider",
    ),
    (
        0x0016_1728,
        a_idle_chase_camera_algorithm_update,
        "IdleChaseCameraAlgorithm_Update",
    ),
    (
        0x0016_1848,
        a_idle_chase_camera_algorithm_reset_for_rider,
        "IdleChaseCameraAlgorithm_ResetForRider",
    ),
    (
        0x0016_8338,
        a_lazy_chase_camera_algorithm_update,
        "LazyChaseCameraAlgorithm_Update",
    ),
    (
        0x0016_8508,
        a_lazy_chase_camera_algorithm_reset_for_rider,
        "LazyChaseCameraAlgorithm_ResetForRider",
    ),
    (
        0x0016_86d0,
        a_look_back_chase_camera_algorithm_update,
        "LookBackChaseCameraAlgorithm_Update",
    ),
    (
        0x0016_8a70,
        a_mid_right_chase_camera_algorithm_update,
        "MidRightChaseCameraAlgorithm_Update",
    ),
    (
        0x0016_8d80,
        a_mid_left_chase_camera_algorithm_update,
        "MidLeftChaseCameraAlgorithm_Update",
    ),
    (
        0x0015_f640,
        a_rider_camera_target_get_steer,
        "RiderCameraTarget_GetSteer",
    ),
    (
        0x0015_f680,
        a_rider_camera_target_get_handplant_data0,
        "RiderCameraTarget_GetHandplantData0",
    ),
    (
        0x0015_f690,
        a_rider_camera_target_get_handplant_data1,
        "RiderCameraTarget_GetHandplantData1",
    ),
    (
        0x0015_f6a0,
        a_rider_camera_target_get_air_time,
        "RiderCameraTarget_GetAirTime",
    ),
    (
        0x0015_f6e0,
        a_rider_camera_target_get_jump_origin,
        "RiderCameraTarget_GetJumpOrigin",
    ),
    (
        0x0015_f6f0,
        a_rider_camera_target_get_jump_dir,
        "RiderCameraTarget_GetJumpDir",
    ),
    (
        0x0015_f700,
        a_rider_camera_target_get_boost,
        "RiderCameraTarget_GetBoost",
    ),
    (
        0x0015_f710,
        a_rider_camera_target_get_slope_term,
        "RiderCameraTarget_GetSlopeTerm",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill, put_vec};
    use ssx3_game_base::camera_target::RiderCameraTarget;
    use ssx3_game_base::replay::adopt_replay;

    const SEEDS: u32 = 200;
    /// Chase algorithm offsets: the look-at target, the owner rig and the eye.
    const CA_TARGET: u32 = 0x20;
    const CA_RIG: u32 = 0x30;
    const CA_EYE: u32 = 0x40;
    const RIDER_STATE: u32 = 0x788;
    /// The gate word of this unit's fakes (the real bodies run when it is off) and where the
    /// wrappers store `v0` and `f0`.
    const GATE: u32 = DATA + 0x7f80;
    const MAGIC: u32 = 0xca36_0006;
    const RES: u32 = DATA + 0x7f90;
    const RESF: u32 = DATA + 0x7f94;
    /// `cInput_getValue`: call counter and the values it answers by call index.
    const GV_N: u32 = DATA + 0x7df0;
    const GV_TAB: u32 = DATA + 0x7e00;
    /// The rig's vector methods (position, front): call counter and the quads they write.
    const POS_N: u32 = DATA + 0x7bf0;
    const POS_TAB: u32 = DATA + 0x7c00;
    /// `GatherRiderState`: call counter and the position quad it writes at `info + 0x10`.
    const GQ_N: u32 = DATA + 0x7af0;
    const GQ_TAB: u32 = DATA + 0x7b00;
    /// `RotateByPitch`: call counter and the look direction it writes.
    const DIR_N: u32 = DATA + 0x79f0;
    const DIR_TAB: u32 = DATA + 0x7a00;
    /// The chase passes' log: call counter and `f12`..`f19` at each call (0x20 bytes each).
    const PASS_N: u32 = DATA + 0x7800;
    const PASS_LOG: u32 = DATA + 0x7000;
    /// Where the `Mat4_ToPosQuat` fake copies the matrix it is given.
    const TPQ_OUT: u32 = DATA + 0x3100;
    /// The algorithm / free camera, its rig, the rig's vtable, the owner, the vtable of the rider
    /// object inside it, the algorithm's own vtable.
    const OBJ: u32 = DATA + 0x1000;
    const RIG: u32 = DATA + 0x2800;
    const VT: u32 = DATA + 0x2900;
    const OWN: u32 = DATA + 0x2a00;
    const VT2: u32 = DATA + 0x2b00;
    const VT3: u32 = DATA + 0x2c00;
    /// The application chain, the camera object, the first camera, its controller, the input
    /// reader, the player table.
    const APP: u32 = DATA + 0x2000;
    const GAME: u32 = DATA + 0x2100;
    const CAMS: u32 = DATA + 0x2200;
    const CAM0: u32 = DATA + 0x2300;
    const CTL: u32 = DATA + 0x2400;
    const INPUT: u32 = DATA + 0x2500;
    /// The replay (the player table's `+0x28` is its pad index): its 0x688 bytes lie clear of
    /// the rig and the vtables.
    const P1: u32 = DATA + 0x5800;
    /// The output pose, the rider camera target, its rider and the rider's state.
    const OUT: u32 = DATA + 0x3000;
    const TARGET: u32 = DATA + 0x3400;
    const RIDER: u32 = DATA + 0x3500;
    const STATE: u32 = DATA + 0x4300;
    /// The method the fixtures put in the rig's vector slots (an unused getter, faked).
    const VECTOR_FN: u32 = 0x0015_f760;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// Argument registers as the compiled caller leaves 32-bit values (sign-extended).
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = sx(*v);
        }
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        let i = r.next_u32() as usize % of.len();
        of[i]
    }

    fn pickf(r: &mut Rng, of: &[f32]) -> u32 {
        let i = r.next_u32() as usize % of.len();
        of[i].to_bits()
    }

    /// A float's bits: ordinary values, zeros and negatives, now and then arbitrary edge bits.
    fn rf(r: &mut Rng) -> u32 {
        if r.next_u32() % 6 == 0 {
            r.edge_f32()
        } else {
            pickf(
                r,
                &[
                    0.0, 0.5, 1.0, -1.0, 2.0, 100.0, -50.0, 0.25, 3.5, 300.0, 0.0078125, 127.0,
                ],
            )
        }
    }

    fn rq(c: &mut Cpu, r: &mut Rng, a: u32) {
        let v = [rf(r), rf(r), rf(r), rf(r)];
        put_vec(c, a, v);
    }

    fn put_f(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// The constants at `gp - off` for every word from `lo` to `hi` (offsets), random.
    fn lits_random(c: &mut Cpu, r: &mut Rng, lo: u32, hi: u32) {
        let mut off = lo;
        while off <= hi {
            let v = rf(r);
            put32(c, GAME_GP - off, v);
            off += 4;
        }
    }

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RES, v);
            }
        };
    }

    macro_rules! store_f0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.f[0];
                c.bus.write32(RESF, v);
            }
        };
    }

    /// The callees the old bodies make that read neither `f12` nor `f13` (or, for `fSinCos`,
    /// only `f12`): the old bodies leave scratch values in them, which the typed bodies do not
    /// reproduce, so they are not compared.
    fn camera_map(c: &mut Cpu, rec: &[u64; 7]) -> Map {
        match fakes::kernel_map(c, rec) {
            Map::Keep => {}
            other => return other,
        }
        let mut x = *rec;
        match rec[0] as u32 {
            SIN_COS => x[6] = 0,
            MAT4_TO_POS_QUAT => {
                x[5] = 0;
                x[6] = 0;
            }
            _ => return Map::Keep,
        }
        Map::As(x)
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0xca36_0000 ^ entry as u64, 0);
                c.pc = entry;
                fix(c, &mut r, seed);
            },
            camera_map,
            &[],
        );
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn answer_f(c: &mut Cpu, bits: u32) {
        c.f[0] = bits;
        c.pc = c.g[RA][0] as u32;
    }

    /// The next call index of the counter at `at`.
    fn next_call(c: &mut Cpu, at: u32) -> u32 {
        let n = c.bus.read32(at);
        c.bus.write32(at, n + 1);
        n
    }

    /// A chase pass: log `f12`..`f19` (they are what the pass reads) and answer.
    fn log_pass(c: &mut Cpu) {
        let n = next_call(c, PASS_N);
        let base = PASS_LOG + 0x20 * (n % 32);
        for i in 0..8 {
            let v = c.f[12 + i as usize];
            c.bus.write32(base + 4 * i, v);
        }
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    $body
                }
            )*

            /// Hook the fakes into the override slots (once per process) and open the gate for
            /// this machine.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
                for at in [GV_N, POS_N, GQ_N, DIR_N, PASS_N] {
                    c.bus.write32(at, 0);
                }
            }
        };
    }

    gated_fakes! {
        fake_getv s10 OVERRIDE_00320BF0 f_00320bf0__generated |c| {
            let n = next_call(c, GV_N);
            let v = c.bus.read32(GV_TAB + 4 * (n % 8));
            answer_f(c, v)
        };
        fake_cos s10 OVERRIDE_0031C040 f_0031c040__generated |c| {
            let x = FpuF32(c.f[12]);
            answer_f(c, (x * fc(0.5) + fc(0.25)).0)
        };
        fake_sin s10 OVERRIDE_0031BF60 f_0031bf60__generated |c| {
            let x = FpuF32(c.f[12]);
            answer_f(c, (x * fc(0.75) - fc(0.125)).0)
        };
        fake_sincos s10 OVERRIDE_0031BE50 f_0031be50__generated |c| {
            let x = FpuF32(c.f[12]);
            let (sp, cp) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
            c.bus.write32(sp, (x * fc(0.75) - fc(0.125)).0);
            c.bus.write32(cp, (x * fc(0.5) + fc(0.25)).0);
            answer(c, 0)
        };
        fake_pose s10 OVERRIDE_0031B748 f_0031b748__generated |c| {
            let m = c.g[A1][0] as u32;
            for i in 0..4 {
                let q = c.bus.read128(m + 16 * i);
                c.bus.write128(TPQ_OUT + 16 * i, q);
            }
            answer(c, 0)
        };
        fake_gather s01 OVERRIDE_00162568 f_00162568__generated |c| {
            log_pass(c);
            let n = next_call(c, GQ_N);
            let q = c.bus.read128(GQ_TAB + 16 * (n & 3));
            let info = c.g[A1][0] as u32;
            c.bus.write128(info + 0x10, q);
            answer(c, 0)
        };
        fake_pass_162998 s01 OVERRIDE_00162998 f_00162998__generated |c| { log_pass(c); answer(c, 0) };
        fake_pass_162a20 s01 OVERRIDE_00162A20 f_00162a20__generated |c| { log_pass(c); answer(c, 0) };
        fake_pass_162b80 s01 OVERRIDE_00162B80 f_00162b80__generated |c| { log_pass(c); answer(c, 0) };
        fake_pass_162c78 s01 OVERRIDE_00162C78 f_00162c78__generated |c| { log_pass(c); answer(c, 0) };
        fake_pass_163010 s01 OVERRIDE_00163010 f_00163010__generated |c| { log_pass(c); answer(c, 0) };
        fake_pass_163270 s01 OVERRIDE_00163270 f_00163270__generated |c| { log_pass(c); answer(c, 0) };
        fake_pass_1633b0 s01 OVERRIDE_001633B0 f_001633b0__generated |c| { log_pass(c); answer(c, 0) };
        fake_pass_163450 s01 OVERRIDE_00163450 f_00163450__generated |c| { log_pass(c); answer(c, 0) };
        fake_pass_162b90 s01 OVERRIDE_00162B90 f_00162b90__generated |c| { log_pass(c); answer(c, 0) };
        fake_pass_1635f8 s01 OVERRIDE_001635F8 f_001635f8__generated |c| { log_pass(c); answer(c, 0) };
        fake_pass_164878 s01 OVERRIDE_00164878 f_00164878__generated |c| { log_pass(c); answer(c, 0) };
        fake_pass_1646a0 s01 OVERRIDE_001646A0 f_001646a0__generated |c| { log_pass(c); answer(c, 0) };
        fake_pass_1641c0 s01 OVERRIDE_001641C0 f_001641c0__generated |c| { log_pass(c); answer(c, 0) };
        fake_pass_1643a8 s01 OVERRIDE_001643A8 f_001643a8__generated |c| { log_pass(c); answer(c, 0) };
        fake_pass_163158 s01 OVERRIDE_00163158 f_00163158__generated |c| { log_pass(c); answer(c, 0) };
        fake_vector s01 OVERRIDE_0015F760 f_0015f760__generated |c| {
            let n = next_call(c, POS_N);
            let q = c.bus.read128(POS_TAB + 16 * (n & 3));
            let out = c.g[A0][0] as u32;
            c.bus.write128(out, q);
            answer(c, 0)
        };
        fake_reset s02 OVERRIDE_00166C60 f_00166c60__generated |c| answer(c, 0);
        fake_init s02 OVERRIDE_00166550 f_00166550__generated |c| answer(c, 0);
        fake_rotate s02 OVERRIDE_001668B8 f_001668b8__generated |c| {
            let n = next_call(c, DIR_N);
            let q = c.bus.read128(DIR_TAB + 16 * (n & 3));
            let out = c.g[A1][0] as u32;
            c.bus.write128(out, q);
            answer(c, 0)
        };
        fake_check s02 OVERRIDE_00168150 f_00168150__generated |c| answer(c, 0);
    }

    /// The tables the fakes answer from: input values, the rig's vectors, the gathered position
    /// and the look direction (now and then all zero).
    fn tables(c: &mut Cpu, r: &mut Rng) {
        arm(c);
        for i in 0..8 {
            let v = rf(r);
            put32(c, GV_TAB + 4 * i, v);
        }
        for i in 0..4 {
            rq(c, r, POS_TAB + 16 * i);
            rq(c, r, GQ_TAB + 16 * i);
            if r.next_u32() % 5 == 0 {
                put_vec(c, DIR_TAB + 16 * i, [0; 4]);
            } else {
                rq(c, r, DIR_TAB + 16 * i);
            }
        }
    }

    /// The application chain `gp - 0x848 -> APP -> GAME` with the camera object and its first
    /// camera's controller and input reader.
    fn app_chain(c: &mut Cpu) {
        put32(c, GAME_GP - 0x848, APP);
        put32(c, APP + APP_GAME, GAME);
        put32(c, GAME + GAME_CAMERAS, CAMS);
        put32(c, CAMS + CAMS_FIRST, CAM0);
        put32(c, CAM0 + CAM_CONTROLLER_A, CTL);
        put32(c, CTL + CONTROLLER_INPUT, INPUT);
    }

    /// A random word aligned to four, as the `short` delta of a vtable slot (negative too).
    fn delta(r: &mut Rng) -> u16 {
        (r.next_u32() as i16 as i32 & !3) as u16
    }

    /// The rig behind `OBJ + 0x30`: its vtable with the position (slot 1) and front (slot 4)
    /// methods, the owner with the rider object whose method 7 answers the AI index.
    fn rig(c: &mut Cpu, r: &mut Rng) {
        put32(c, OBJ + CA_RIG, RIG);
        put32(c, RIG, VT);
        put32(c, RIG + RIG_OWNER, OWN);
        for slot in [SLOT_POSITION, SLOT_FRONT] {
            let d = delta(r);
            c.bus.write16(VT + 8 * slot, d);
            put32(c, VT + 8 * slot + 4, VECTOR_FN);
        }
        put32(c, OWN + OWNER_RIDER, VT2);
        let d = delta(r);
        c.bus.write16(VT2 + 8 * SLOT_RIDER_INDEX, d);
        put32(c, VT2 + 8 * SLOT_RIDER_INDEX + 4, fakes::FAKE);
        put32(c, OBJ + CA_VTABLE, VT3);
        let d = delta(r);
        c.bus.write16(VT3 + 8 * SLOT_NOTIFY, d);
        put32(c, VT3 + 8 * SLOT_NOTIFY + 4, fakes::FAKE + 0x10);
    }

    /// What the rider-index method (the first call of a reset, a fake at `FAKE`) answers.
    fn rider_answer() -> u64 {
        0x0080_0000 + (fakes::mix(fakes::FAKE as u64) & 0x3fff0)
    }

    /// The subject id of a reset: the rider's (a match), one off, one that matches only in the
    /// low 32 bits, and zero.
    fn reset_id(r: &mut Rng) -> u64 {
        let a = rider_answer();
        match r.next_u32() % 5 {
            0 | 1 => a,
            2 => a + 1,
            3 => a | 1 << 32,
            _ => 0,
        }
    }

    /// The fixture of the `*_ResetForRider`s.
    fn reset_fixture(c: &mut Cpu, r: &mut Rng) {
        tables(c, r);
        fill(c, r, OBJ, 0x100);
        rig(c, r);
        let id = reset_id(r);
        c.g[A0][0] = sx(OBJ);
        c.g[A1][0] = id;
    }

    // --- The rider camera target's getters. -------------------------------------------------------

    /// The target's rider and its state, filled with random words.
    fn rider_chain(c: &mut Cpu, r: &mut Rng) {
        put32(c, TARGET + TARGET_RIDER, RIDER);
        fill(c, r, RIDER, 0x200);
        for off in [0x1f0, 0x2fc, 0x220] {
            let v = rf(r);
            put32(c, RIDER + off, v);
        }
        put32(c, RIDER + RIDER_STATE, STATE);
        fill(c, r, STATE, 0x40);
        args(c, &[TARGET]);
        // Half the seeds: the target is a live typed object with a wrong rider word behind it.
        crate::difftest::maybe_stale::<RiderCameraTarget>(c, r, TARGET);
    }

    macro_rules! float_getter_test {
        ($test:ident, $addr:expr, $gen:ident, $adapter:ident) => {
            #[test]
            fn $test() {
                store_f0!(t, $adapter);
                run(t, $addr, SEEDS, &|c, r, _| rider_chain(c, r));
            }
        };
    }

    macro_rules! pointer_getter_test {
        ($test:ident, $addr:expr, $gen:ident, $adapter:ident) => {
            #[test]
            fn $test() {
                store_v0!(t, $adapter);
                run(t, $addr, SEEDS, &|c, r, _| rider_chain(c, r));
            }
        };
    }

    float_getter_test!(
        get_steer_boundary,
        0x0015_f640,
        f_0015f640__generated,
        a_rider_camera_target_get_steer
    );
    pointer_getter_test!(
        get_handplant_data0_boundary,
        0x0015_f680,
        f_0015f680__generated,
        a_rider_camera_target_get_handplant_data0
    );
    pointer_getter_test!(
        get_handplant_data1_boundary,
        0x0015_f690,
        f_0015f690__generated,
        a_rider_camera_target_get_handplant_data1
    );
    float_getter_test!(
        get_air_time_boundary,
        0x0015_f6a0,
        f_0015f6a0__generated,
        a_rider_camera_target_get_air_time
    );
    pointer_getter_test!(
        get_jump_origin_boundary,
        0x0015_f6e0,
        f_0015f6e0__generated,
        a_rider_camera_target_get_jump_origin
    );
    pointer_getter_test!(
        get_jump_dir_boundary,
        0x0015_f6f0,
        f_0015f6f0__generated,
        a_rider_camera_target_get_jump_dir
    );
    float_getter_test!(
        get_boost_boundary,
        0x0015_f700,
        f_0015f700__generated,
        a_rider_camera_target_get_boost
    );
    float_getter_test!(
        get_slope_term_boundary,
        0x0015_f710,
        f_0015f710__generated,
        a_rider_camera_target_get_slope_term
    );

    // --- The fixed direction and the manual cameras. ----------------------------------------------

    /// The horizontal offset longer than zero (the eye is placed), zero in x, y and w (nothing
    /// but the verify), or zero in x and y with a w (the length comes from the w lane).
    #[test]
    fn apply_fixed_direction_boundary() {
        run(
            a_chase_camera_apply_fixed_direction,
            0x0016_5540,
            SEEDS,
            &|c, r, _| {
                tables(c, r);
                fill(c, r, OBJ, 0x100);
                let eye = [rf(r), rf(r), rf(r), rf(r)];
                let mut target = [rf(r), rf(r), rf(r), rf(r)];
                match r.next_u32() % 8 {
                    0 | 1 => {
                        target[0] = eye[0];
                        target[1] = eye[1];
                        target[3] = eye[3];
                    }
                    2 => {
                        target[0] = eye[0];
                        target[1] = eye[1];
                    }
                    _ => {}
                }
                put_vec(c, OBJ + CA_TARGET, target);
                put_vec(c, OBJ + CA_EYE, eye);
                rq(c, r, WORLD_SIDE);
                rq(c, r, WORLD_UP);
                c.f[12] = rf(r);
                args(c, &[OBJ]);
            },
        );
    }

    /// The pose of a random position, pitch and heading about random axes; the matrix handed to
    /// `Mat4_ToPosQuat` is compared through the fake that copies it out.
    #[test]
    fn get_view_boundary() {
        store_v0!(t, a_manual_cam_algo_base_get_view);
        run(t, 0x0015_f9b8, SEEDS, &|c, r, _| {
            tables(c, r);
            fill(c, r, OBJ, 0x40);
            for i in 0..4 {
                rq(c, r, IDENTITY + 0x10 * i);
            }
            rq(c, r, PITCH_AXIS);
            rq(c, r, WORLD_UP);
            rq(c, r, OBJ + MC_POS);
            let (p, h) = (rf(r), rf(r));
            put_f(c, OBJ + MC_PITCH, p);
            put_f(c, OBJ + MC_HEADING, h);
            args(c, &[OUT, OBJ]);
        });
    }

    /// The constants of the free camera: turn rates, the pitch limits (in range, below, above),
    /// the turn; the inputs come from the fake's table (speed below and above 2, any sign).
    fn free_camera_lits(c: &mut Cpu, r: &mut Rng) {
        let l = [
            (0x6c44, pickf(r, &[0.01, 0.5, 1.0, -0.25])),
            (0x6c40, pickf(r, &[1.0, 0.628, 2.0, -1.0])),
            (0x6c3c, pickf(r, &[-1.5, -1.0, 0.0, -100.0])),
            (0x6c38, pickf(r, &[1.5, 1.0, 100.0, -1.0])),
            (0x6c34, pickf(r, &[0.159, 1.0, -0.159, 0.5])),
            (0x6c30, pickf(r, &[6.28, 1.0, 2.0])),
        ];
        for (off, v) in l {
            put32(c, GAME_GP - off, v);
        }
    }

    /// Pitch below, in and above its range, heading wrapped up and down (the floor correction
    /// for negative fractions included), any sign of the inputs.
    #[test]
    fn manual_cam_algo_update_boundary() {
        run(a_manual_cam_algo_update, 0x0015_fd50, SEEDS, &|c, r, _| {
            tables(c, r);
            app_chain(c);
            fill(c, r, OBJ, 0x40);
            free_camera_lits(c, r);
            rq(c, r, OBJ + MC_POS);
            let (p, h) = (rf(r), rf(r));
            put_f(c, OBJ + MC_PITCH, p);
            put_f(c, OBJ + MC_HEADING, h);
            args(c, &[OBJ]);
            // Half the seeds: the view manager is a live typed object with wrong bytes
            // behind it.
            if r.next_u32() % 2 == 1 {
                crate::difftest::adopt_stale::<ssx3_game_base::view_man::GameViewMan>(c, CAMS);
            }
        });
    }

    /// The orbit camera: the pad table (four pads), heading above the turn / below zero / in
    /// range, pitch below zero / in range / above its maximum, distance below 150 / in range /
    /// above its maximum, a zero look direction (the reciprocal of zero).
    #[test]
    fn manual_chase_camera_algorithm_update_boundary() {
        run(
            a_manual_chase_camera_algorithm_update,
            0x0016_04b8,
            SEEDS,
            &|c, r, seed| {
                tables(c, r);
                put32(c, GAME_GP - 0x848, APP);
                put32(c, APP + APP_GAME, GAME);
                put32(c, GAME + GAME_PLAYERS, P1);
                let index = pick(r, &[0, 1, 2, 3]);
                put32(c, P1 + PLAYERS_PAD_INDEX, index);
                for i in 0..4 {
                    let v = r.next_u32() & !3;
                    put32(c, APP + APP_PADS + 4 * i, v);
                }
                fill(c, r, OBJ, 0x40);
                lits_random(c, r, 0x6bf8, 0x6c18);
                put32(c, GAME_GP - 0x6bf8, pickf(r, &[0.05, 1.0, 100.0, -0.5]));
                put32(c, GAME_GP - 0x6bf4, pickf(r, &[6.28, 1.0, 0.5]));
                put32(c, GAME_GP - 0x6bf0, pickf(r, &[0.05, 1.0, 0.01, -2.0]));
                put32(c, GAME_GP - 0x6bec, pickf(r, &[1.508, 0.5, -1.0]));
                put32(c, GAME_GP - 0x6be8, pickf(r, &[850.0, 200.0, 100.0]));
                for g in [G_HEADING, G_PITCH, G_DISTANCE] {
                    let v = pickf(r, &[0.0, 1.0, -1.0, 6.0, 7.0, 0.5, 300.0, 1000.0, -100.0]);
                    put32(c, g, v);
                }
                args(c, &[OBJ]);
                // Half the seeds adopt the replay after its last raw write.
                if seed % 2 == 1 {
                    adopt_replay(c, P1);
                }
            },
        );
    }

    /// The reset of the orbit camera: the rider is the id (the reset runs), is off by one, matches
    /// only in the low 32 bits, or the id is zero.
    #[test]
    fn manual_chase_camera_algorithm_reset_for_rider_boundary() {
        run(
            a_manual_chase_camera_algorithm_reset_for_rider,
            0x0016_06d8,
            SEEDS,
            &|c, r, _| reset_fixture(c, r),
        );
    }

    // --- The idle and lazy chase cameras. ----------------------------------------------------------

    /// The camera target (the rig's position plus world up times the lift), as the update puts it.
    fn lifted(c: &mut Cpu, pos: V4, lift: u32) -> V4 {
        let up = rdq(c, WORLD_UP);
        vadd(pos, vscale(up, vu(FpuF32(lift))))
    }

    /// The eye of a chase update: the target (a zero offset), or off the target by an amount
    /// from `lens` along x with random y / z offsets.
    fn eye_near(c: &mut Cpu, r: &mut Rng, target: V4, lens: &[f32]) {
        let mut eye = target;
        match r.next_u32() % 4 {
            0 => {}
            1 => {
                let l = f32::from_bits(pickf(r, lens));
                eye[0] = target[0] - vu(fc(l));
            }
            _ => {
                eye = [
                    target[0] - vu(FpuF32(rf(r))),
                    target[1] - vu(FpuF32(rf(r))),
                    target[2] - vu(FpuF32(rf(r))),
                    target[3],
                ];
            }
        }
        wrq(c, OBJ + CA_EYE, eye);
    }

    /// The eye on the target (nothing more), off it.
    #[test]
    fn idle_chase_camera_algorithm_update_boundary() {
        run(
            a_idle_chase_camera_algorithm_update,
            0x0016_1728,
            SEEDS,
            &|c, r, _| {
                tables(c, r);
                fill(c, r, OBJ, 0x40);
                rig(c, r);
                lits_random(c, r, 0x6b34, 0x6b5c);
                let lift = pickf(r, &[13.5, 1.0, 0.0, -2.0]);
                put32(c, GAME_GP - 0x6b3c, lift);
                put32(c, GAME_GP - 0x6b38, pickf(r, &[531.66, 1.0, 10.0]));
                put32(c, GAME_GP - 0x6b34, pickf(r, &[0.785, 1.0, 2.0]));
                rq(c, r, WORLD_UP);
                // The position the first vector call of the rig answers.
                let pos = rdq(c, POS_TAB);
                let target = lifted(c, pos, lift);
                eye_near(c, r, target, &[100.0, 300.0, 1000.0, 0.5]);
                args(c, &[OBJ]);
            },
        );
    }

    #[test]
    fn idle_chase_camera_algorithm_reset_for_rider_boundary() {
        run(
            a_idle_chase_camera_algorithm_reset_for_rider,
            0x0016_1848,
            SEEDS,
            &|c, r, _| {
                reset_fixture(c, r);
                lits_random(c, r, 0x6b2c, 0x6b30);
                rq(c, r, WORLD_UP);
                rq(c, r, WORLD_SIDE);
            },
        );
    }

    /// The eye on the target (nothing more), nearer than the minimum distance (blend 0), in the
    /// ramp, beyond the maximum (blend 1).
    #[test]
    fn lazy_chase_camera_algorithm_update_boundary() {
        run(
            a_lazy_chase_camera_algorithm_update,
            0x0016_8338,
            SEEDS,
            &|c, r, _| {
                tables(c, r);
                fill(c, r, OBJ, 0x40);
                lits_random(c, r, 0x6758, 0x6774);
                let lift = pickf(r, &[2.36, 1.0, 0.0, -2.0]);
                put32(c, GAME_GP - 0x6754, lift);
                put32(c, GAME_GP - 0x6750, pickf(r, &[180.19, 1.0, 10.0]));
                put32(c, GAME_GP - 0x674c, pickf(r, &[188.07, 50.0, 400.0]));
                put32(c, GAME_GP - 0x6748, pickf(r, &[775.46, 600.0, 1000.0]));
                put32(c, GAME_GP - 0x6744, pickf(r, &[587.39, 1.0, 100.0]));
                put32(c, GAME_GP - 0x6740, pickf(r, &[0.9917, 0.5, 1.0]));
                put32(c, GAME_GP - 0x673c, pickf(r, &[0.8601, 0.25, 0.0]));
                rq(c, r, WORLD_UP);
                let gathered = rdq(c, GQ_TAB);
                let target = lifted(c, gathered, lift);
                eye_near(c, r, target, &[100.0, 190.0, 300.0, 500.0, 800.0, 1000.0]);
                args(c, &[OBJ]);
            },
        );
    }

    #[test]
    fn lazy_chase_camera_algorithm_reset_for_rider_boundary() {
        run(
            a_lazy_chase_camera_algorithm_reset_for_rider,
            0x0016_8508,
            SEEDS,
            &|c, r, _| {
                reset_fixture(c, r);
                rq(c, r, WORLD_UP);
            },
        );
    }

    // --- The look-back and mid chase cameras. ------------------------------------------------------

    /// The target and eye random, the eye now and then on the target (a zero line).
    fn chase_pose(c: &mut Cpu, r: &mut Rng) {
        rq(c, r, OBJ + CA_TARGET);
        let target = rdq(c, OBJ + CA_TARGET);
        if r.next_u32() % 6 == 0 {
            wrq(c, OBJ + CA_EYE, target);
        } else {
            rq(c, r, OBJ + CA_EYE);
        }
    }

    /// The line from the eye to the target of zero length and not; the pass calls' float
    /// registers are logged by the fakes and compared through RAM.
    #[test]
    fn look_back_chase_camera_algorithm_update_boundary() {
        run(
            a_look_back_chase_camera_algorithm_update,
            0x0016_86d0,
            SEEDS,
            &|c, r, _| {
                tables(c, r);
                fill(c, r, OBJ, 0x40);
                rig(c, r);
                lits_random(c, r, 0x66dc, 0x6738);
                put32(c, GAME_GP - 0x66d8, pickf(r, &[294.94, 1.0, -10.0, 0.0]));
                chase_pose(c, r);
                args(c, &[OBJ]);
            },
        );
    }

    #[test]
    fn mid_right_chase_camera_algorithm_update_boundary() {
        run(
            a_mid_right_chase_camera_algorithm_update,
            0x0016_8a70,
            SEEDS,
            &|c, r, _| {
                tables(c, r);
                fill(c, r, OBJ, 0x40);
                lits_random(c, r, 0x6614, 0x66bc);
                args(c, &[OBJ]);
            },
        );
    }

    #[test]
    fn mid_left_chase_camera_algorithm_update_boundary() {
        run(
            a_mid_left_chase_camera_algorithm_update,
            0x0016_8d80,
            SEEDS,
            &|c, r, _| {
                tables(c, r);
                fill(c, r, OBJ, 0x40);
                lits_random(c, r, 0x6550, 0x65f8);
                args(c, &[OBJ]);
            },
        );
    }
}
