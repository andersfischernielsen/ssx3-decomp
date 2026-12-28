//! `src/camera/script/scriptcontroller.cpp`, native (cluster n32, list
//! `list-n32-camera-scriptcontroller-3`): the two script-camera `GetView` bodies
//! (`SubjectScriptCameraAlgo_GetView` and `AlgorithmicScriptCameraAlgo_GetView`), the
//! algorithmic script camera's constructor and reset, the camera trigger list's deleting
//! destructor, `Math_WrapAngleClampHalfPi` and `ScriptCamController_Update`.
//!
//! The objects stay in guest RAM where the register-level camera code still reads them,
//! through named offsets: a script camera has its position (`+0x30`), script angles
//! (`+0x40` pitch, `+0x44` and `+0x48`) and its wobble sub-object (`+0x70`); the algorithmic
//! algorithm has its vtable word (`+0x10`), kind (`+0xc`), default state quad (`+0x30`) and
//! angles; the controller has the list-head pointer at `+0x8`, each node its algorithm (`+0`),
//! progress (`+0x4`), weight (`+0xc`) and next node (`+0x14`), and each algorithm its vtable
//! (`+0x10`, update slot at byte offset `+0x28`) and script-object pointer (`+0x14`). The
//! script object (`cScriptObjCamera`) is typed: the update reads its weight (`mWeight`) through
//! [`ScriptObjCamera`](ssx3_game_base::script_engine::ScriptObjCamera).
//!
//! Calls into code that is still register-level (the script-camera constructor, the wobble
//! methods, `Math_SinCos`, `Mat4_ToPosQuat`, `operator delete`, the virtual methods) stay
//! `gcall`s by address, so the call logs match the old bodies'.
//!
//! Floats: FPU arithmetic goes through [`FpuF32`] in the old operation order, the VU0 macro
//! code (the vector add, the translation and rotation matrix products built from `mula` /
//! `madda` / `madd`) through [`VuF32`] lane by lane in the old instruction order. The scratch
//! buffers a register-level callee fills (the wobble offset, the three sine / cosine pairs and
//! the matrix) live in a frame of the old size at its old offsets; the rotation matrices and
//! the matrix under construction are Rust values. `f12` / `f13` are set where the old bodies
//! set them (the wobble angles, the pitch / negative roll / yaw angles, and the stale FPU
//! products the rotation code leaves behind at the following calls).
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the update loop, stack
//! frames (except the scratch frame above), VU0 register and accumulator leftovers, FCC
//! leftovers, the stale `a1`..`a3` lanes a callee does not take, and the volatile `v0` the
//! void update leaves on an empty list. Kernel services: none.

use crate::abi::{arg, ret, set_ret};
use crate::call::{Unwound, gcall};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::script_engine::read_script_obj_camera;

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

/// `ScriptCameraAlgo_ctor(algo)`: the script camera base constructor.
const SCRIPT_CAMERA_ALGO_CTOR: u32 = 0x0016_9418;
/// `CameraWobble_Init(wobble)`.
const CAMERA_WOBBLE_INIT: u32 = 0x0015_fff0;
/// `CameraWobble_GetOffset(Vec4* out, wobble, f12, f13)`.
const CAMERA_WOBBLE_GET_OFFSET: u32 = 0x0016_0228;
/// `CameraWobble_Phase(wobble)` (result in `f0`).
const CAMERA_WOBBLE_PHASE: u32 = 0x0016_03f0;
/// `Math_SinCos(float* sin, float* cos, float angle)` (`angle` in `f12`).
const MATH_SIN_COS: u32 = 0x0031_be50;
/// `Mat4_ToPosQuat(tPose* out, const Mat4* matrix)`.
const MAT4_TO_POS_QUAT: u32 = 0x0031_b748;
/// `operator delete(void* ptr)`.
const BUILTIN_DELETE: u32 = 0x0031_7e50;
/// `ScriptCameraAlgo::GetScriptObj(algo)`.
const SCRIPT_CAMERA_ALGO_GET_SCRIPT_OBJ: u32 = 0x0016_94b0;

// --- Guest data. -------------------------------------------------------------------------------

/// The identity matrix and the three world axes, in `.bss` at boot.
const IDENTITY_MAT: u32 = 0x004f_f1a0;
const AXIS_X: u32 = 0x004f_f140;
const AXIS_Z: u32 = 0x004f_f150;
const AXIS_Y: u32 = 0x004f_f160;
/// The algorithmic script camera's method table (`D_0045C718`).
const ALGORITHMIC_VTABLE: u32 = 0x0045_c718;
/// The default state quad copied into an algorithmic script camera (`D_004FF130`).
const DEFAULT_STATE_QUAD: u32 = 0x004f_f130;

// A script camera.
const CAM_POSITION: u32 = 0x30;
const CAM_ANGLE_PITCH: u32 = 0x40;
const CAM_ANGLE_A: u32 = 0x44;
const CAM_ANGLE_B: u32 = 0x48;
const CAM_WOBBLE: u32 = 0x70;

// The algorithmic script camera's own fields.
const ALGO_KIND: u32 = 0xc;
const ALGO_VTABLE: u32 = 0x10;
const ALGO_STATE: u32 = 0x30;
const ALGORITHMIC_KIND: u32 = 0x59;
/// The virtual `Reset(this, rider)` slot of a camera algorithm (and its function word).
const VT_RESET: u32 = 0x18;

// The script camera controller and its algorithm list.
const CTRL_LIST: u32 = 0x8;
const NODE_ALGO: u32 = 0x0;
const NODE_PROGRESS: u32 = 0x4;
const NODE_WEIGHT: u32 = 0xc;
const NODE_NEXT: u32 = 0x14;
/// The virtual `Update(this)` slot of a camera algorithm (and its function word).
const VT_UPDATE: u32 = 0x28;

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

/// A VU result as an FPU value and back (the bits move through `cfc2` / `mtc1`).
fn vu(f: FpuF32) -> VuF32 {
    VuF32(f.0)
}

/// `vadd.xyzw`.
fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

/// The VU0 matrix-by-vector product: `mula` (`rows[0] * v.x`), `madda` (`+ rows[1] * v.y`,
/// `+ rows[2] * v.z`) and `madd` (`+ rows[3] * v.w`), lane by lane.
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

/// `m = m * rot`, each result row `vecmat(m, rot[row])`.
fn rotate_matrix(m: &[V4; 4], rot: &[V4; 4]) -> [V4; 4] {
    [
        vecmat(m, rot[0]),
        vecmat(m, rot[1]),
        vecmat(m, rot[2]),
        vecmat(m, rot[3]),
    ]
}

/// The three-axis rotation matrix the script camera builds (`t = 1 - cos`, the FPU operations
/// in their order) with the fourth row `(0, 0, 0, 1)`. `f12` / `f13` are the stale products
/// the old body leaves in those registers (`sin * ax`, `sin * az`).
struct Rotation {
    rows: [V4; 4],
    f12: FpuF32,
    f13: FpuF32,
}

fn axis_angle_rows(axis: [FpuF32; 3], sin: FpuF32, cos: FpuF32) -> Rotation {
    let [ax, ay, az] = axis;
    let t = FpuF32::ONE - cos;
    let t_az = t * az;
    let t_ax = t * ax;
    let t_ay = t * ay;
    let s_az = sin * az;
    let s_ax = sin * ax;
    let s_ay = sin * ay;
    let r00 = t_ax * ax + cos;
    let r01 = t_ay * ax - s_az;
    let r02 = t_az * ax + s_ay;
    let r10 = t_ax * ay + s_az;
    let r11 = t_ay * ay + cos;
    let r12 = t_az * ay - s_ax;
    let r20 = t_ax * az - s_ay;
    let r21 = t_ay * az + s_ax;
    let r22 = t_az * az + cos;
    let z = VuF32::ZERO;
    Rotation {
        rows: [
            [vu(r00), vu(r01), vu(r02), z],
            [vu(r10), vu(r11), vu(r12), z],
            [vu(r20), vu(r21), vu(r22), z],
            [z, z, z, VuF32::ONE],
        ],
        f12: s_ax,
        f13: s_az,
    }
}

fn rd_axis(c: &mut Cpu, a: u32) -> [FpuF32; 3] {
    [rdf(c, a), rdf(c, a + 4), rdf(c, a + 8)]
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

// --- The script camera views. ------------------------------------------------------------------

/// Shared body of `SubjectScriptCameraAlgo_GetView` and `AlgorithmicScriptCameraAlgo_GetView`:
/// build `m = identity`, translate it by `position + wobble offset`, rotate it about X by
/// `pitch + wobble phase`, about Z by `-angleB`, about Y by `angleA`, and turn it into the
/// output pose with `Mat4_ToPosQuat`. Returns `out`.
fn script_camera_get_view(c: &mut Cpu, out: u32, cam: u32, wobble: u32) -> R<u32> {
    framed(c, 0x150, |c, buf| {
        let mut m = [
            rdq(c, IDENTITY_MAT),
            rdq(c, IDENTITY_MAT + 0x10),
            rdq(c, IDENTITY_MAT + 0x20),
            rdq(c, IDENTITY_MAT + 0x30),
        ];
        c.f[13] = rdf(c, cam + CAM_ANGLE_B).0;
        c.f[12] = rdf(c, cam + CAM_ANGLE_A).0;
        gcall(c, CAMERA_WOBBLE_GET_OFFSET, [buf + 0x50, wobble])?;
        let offset = rdq(c, buf + 0x50);
        let position = rdq(c, cam + CAM_POSITION);
        let moved = vadd(position, offset);
        m[3] = vecmat(&m, moved);
        gcall(c, CAMERA_WOBBLE_PHASE, [wobble])?;
        let phase = FpuF32(c.f[0]);
        let pitch = rdf(c, cam + CAM_ANGLE_PITCH) + phase;
        c.f[12] = pitch.0;
        gcall(c, MATH_SIN_COS, [buf + 0xb0, buf + 0xb4])?;
        let sin = rdf(c, buf + 0xb0);
        let cos = rdf(c, buf + 0xb4);
        let axis = rd_axis(c, AXIS_X);
        let r = axis_angle_rows(axis, sin, cos);
        c.f[12] = r.f12.0;
        c.f[13] = r.f13.0;
        m = rotate_matrix(&m, &r.rows);
        let roll = -rdf(c, cam + CAM_ANGLE_B);
        c.f[12] = roll.0;
        gcall(c, MATH_SIN_COS, [buf + 0xb8, buf + 0xbc])?;
        let sin = rdf(c, buf + 0xb8);
        let cos = rdf(c, buf + 0xbc);
        let axis = rd_axis(c, AXIS_Z);
        let r = axis_angle_rows(axis, sin, cos);
        c.f[12] = r.f12.0;
        c.f[13] = r.f13.0;
        m = rotate_matrix(&m, &r.rows);
        let yaw = rdf(c, cam + CAM_ANGLE_A);
        c.f[12] = yaw.0;
        gcall(c, MATH_SIN_COS, [buf + 0xc0, buf + 0xc4])?;
        let sin = rdf(c, buf + 0xc0);
        let cos = rdf(c, buf + 0xc4);
        let axis = rd_axis(c, AXIS_Y);
        let r = axis_angle_rows(axis, sin, cos);
        c.f[12] = r.f12.0;
        c.f[13] = r.f13.0;
        m = rotate_matrix(&m, &r.rows);
        for (i, row) in m.iter().enumerate() {
            wrq(c, buf + 0x10 * i as u32, *row);
        }
        gcall(c, MAT4_TO_POS_QUAT, [out, buf])?;
        Ok(out)
    })
}

/// `void SubjectScriptCameraAlgo_GetView(tPose* out, ScriptCamera* cam)` (0x16a868): the view
/// of the camera with the wobble sub-object at `cam + 0x70`.
pub fn subject_script_camera_get_view(c: &mut Cpu, out: u32, cam: u32) -> R<u32> {
    script_camera_get_view(c, out, cam, cam.wrapping_add(CAM_WOBBLE))
}

// --- AlgorithmicScriptCameraAlgo_ctor. ---------------------------------------------------------

/// `AlgorithmicScriptCameraAlgo* AlgorithmicScriptCameraAlgo_ctor(this)` (0x16ad38): construct
/// the script camera base, install the algorithmic method table and initialise the wobble
/// sub-object at `this + 0x70`, then set kind 0x59, copy the default state quad to `this + 0x30`
/// and clear the three script angles. Returns `this`.
pub fn algorithmic_script_camera_algo_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    gcall(c, SCRIPT_CAMERA_ALGO_CTOR, [this])?;
    wr32(c, this + ALGO_VTABLE, ALGORITHMIC_VTABLE);
    gcall(c, CAMERA_WOBBLE_INIT, [this.wrapping_add(CAM_WOBBLE)])?;
    let state = c.bus.read128(DEFAULT_STATE_QUAD);
    wr32(c, this + ALGO_KIND, ALGORITHMIC_KIND);
    c.bus.write128(this.wrapping_add(ALGO_STATE), state);
    wr32(c, this + CAM_ANGLE_PITCH, 0);
    wr32(c, this + CAM_ANGLE_A, 0);
    wr32(c, this + CAM_ANGLE_B, 0);
    Ok(this)
}

// --- AlgorithmicScriptCameraAlgo_Reset. --------------------------------------------------------

/// `void AlgorithmicScriptCameraAlgo_Reset(this)` (0x16b150): call the algorithm's virtual
/// reset slot (`+0x18`, with the signed `this` delta) with `rider = 0`.
pub fn algorithmic_script_camera_algo_reset(c: &mut Cpu, this: u32) -> R<()> {
    let vt = rd32(c, this.wrapping_add(ALGO_VTABLE));
    let delta = c.lh(vt.wrapping_add(VT_RESET)) as u32;
    let func = rd32(c, vt.wrapping_add(VT_RESET + 4));
    gcall(c, func, [this.wrapping_add(delta), 0])?;
    Ok(())
}

/// `void AlgorithmicScriptCameraAlgo_GetView(tPose* out, ScriptCamera* cam)` (0x16b7b8): the
/// view of the camera with the wobble sub-object at `cam + 0x70`.
pub fn algorithmic_script_camera_get_view(c: &mut Cpu, out: u32, cam: u32) -> R<u32> {
    script_camera_get_view(c, out, cam, cam.wrapping_add(CAM_WOBBLE))
}

// --- CameraTriggerList_dtor. -------------------------------------------------------------------

/// `void CameraTriggerList_dtor(CameraTriggerList* this, int flags)` (0x16bef8): free the
/// object with `operator delete` when `flags & 1`.
pub fn camera_trigger_list_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    if flags & 1 != 0 {
        gcall(c, BUILTIN_DELETE, [this])?;
    }
    Ok(())
}

// --- Math_WrapAngleClampHalfPi. ----------------------------------------------------------------

/// `float Math_WrapAngleClampHalfPi(float* angle)` (0x16bd30): wrap `*angle` into
/// `[-pi/2, pi/2)`: `n = trunc(scale * *angle + 0.5)` with the floor correction when the sum
/// is below its converted value, `wrapped = *angle - n * k`, store it, then store
/// `min(wrapped, limit)` when `low <= wrapped`, else `low`. The GP-relative constants are
/// `scale` (`gp - 0x6470`), `k` (`gp - 0x646c`), `low` (`gp - 0x6468`) and `limit`
/// (`gp - 0x6464`).
pub fn math_wrap_angle_clamp_half_pi(c: &mut Cpu, angle: u32) {
    let gp = c.g[GP][0] as u32;
    let scale = rdf(c, gp.wrapping_sub(0x6470));
    let input = rdf(c, angle);
    let f0 = scale * input + FpuF32(0x3f00_0000);
    let mut n = FpuF32::from_i32(f0.to_i32());
    if f0.lt(n) {
        n = n - FpuF32::ONE;
    }
    let k = rdf(c, gp.wrapping_sub(0x646c));
    let low = rdf(c, gp.wrapping_sub(0x6468));
    let limit = rdf(c, gp.wrapping_sub(0x6464));
    let wrapped = input - k * n;
    wrf(c, angle, wrapped);
    let clamped = if low.le(wrapped) {
        wrapped.min(limit)
    } else {
        low
    };
    wrf(c, angle, clamped);
    c.f[0] = wrapped.0;
}

// --- ScriptCamController_Update. ---------------------------------------------------------------

/// `void ScriptCamController::Update(this)` (0x169368): for every algorithm node of the list
/// at `this + 0x8`, read its script camera's weight (`mWeight`), store it as the node's
/// `progress` (`+0x4`) and the smoothstep `3p^2 - 2p^3` clamped to 1.0 as its `weight` (`+0xc`),
/// then call the algorithm's virtual update slot (`+0x28` with its signed `this` delta).
/// The algorithm, vtable and next node are read after each call that can change them.
pub fn script_cam_controller_update(c: &mut Cpu, this: u32) -> R<()> {
    let list = rd32(c, this.wrapping_add(CTRL_LIST));
    let mut node = rd32(c, list);
    if node == 0 {
        return Ok(());
    }
    let three = FpuF32(0x4040_0000);
    loop {
        let algo = rd32(c, node.wrapping_add(NODE_ALGO));
        let script_obj = gcall(c, SCRIPT_CAMERA_ALGO_GET_SCRIPT_OBJ, [algo])?;
        let t = FpuF32::from_f32(read_script_obj_camera(c, script_obj, |o| o.weight));
        let sq = t * t;
        let raw = sq * three - (sq + sq) * t;
        wr32(c, node.wrapping_add(NODE_PROGRESS), t.0);
        let weight = if FpuF32::ONE.lt(raw) {
            FpuF32::ONE
        } else {
            raw
        };
        wr32(c, node.wrapping_add(NODE_WEIGHT), weight.0);
        let algo = rd32(c, node.wrapping_add(NODE_ALGO));
        let vt = rd32(c, algo.wrapping_add(ALGO_VTABLE));
        let delta = c.lh(vt.wrapping_add(VT_UPDATE)) as u32;
        let func = rd32(c, vt.wrapping_add(VT_UPDATE + 4));
        gcall(c, func, [algo.wrapping_add(delta)])?;
        node = rd32(c, node.wrapping_add(NODE_NEXT));
        if node == 0 {
            break;
        }
    }
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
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

fn a_subject_script_camera_get_view(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = subject_script_camera_get_view(c, arg(c, 0), arg(c, 1));
    done(c, ra, r);
}

fn a_algorithmic_script_camera_algo_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = algorithmic_script_camera_algo_ctor(c, arg(c, 0));
    done(c, ra, r);
}

fn a_algorithmic_script_camera_algo_reset(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = algorithmic_script_camera_algo_reset(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_algorithmic_script_camera_get_view(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = algorithmic_script_camera_get_view(c, arg(c, 0), arg(c, 1));
    done(c, ra, r);
}

fn a_camera_trigger_list_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = camera_trigger_list_dtor(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_math_wrap_angle_clamp_half_pi(c: &mut Cpu) {
    math_wrap_angle_clamp_half_pi(c, arg(c, 0));
    ret(c);
}

fn a_script_cam_controller_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = script_cam_controller_update(c, arg(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0016_a868,
        a_subject_script_camera_get_view,
        "SubjectScriptCameraAlgo_GetView",
    ),
    (
        0x0016_ad38,
        a_algorithmic_script_camera_algo_ctor,
        "AlgorithmicScriptCameraAlgo_ctor",
    ),
    (
        0x0016_b150,
        a_algorithmic_script_camera_algo_reset,
        "AlgorithmicScriptCameraAlgo_Reset",
    ),
    (
        0x0016_b7b8,
        a_algorithmic_script_camera_get_view,
        "AlgorithmicScriptCameraAlgo_GetView",
    ),
    (
        0x0016_bef8,
        a_camera_trigger_list_dtor,
        "CameraTriggerList_dtor",
    ),
    (
        0x0016_bd30,
        a_math_wrap_angle_clamp_half_pi,
        "Math_WrapAngleClampHalfPi",
    ),
    (
        0x0016_9368,
        a_script_cam_controller_update,
        "ScriptCamController_Update",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill, put_vec};
    use ssx3_game_base::script_engine::ScriptObjCamera;

    const SEEDS: u32 = 200;
    /// The algorithm's script-object pointer held by `ScriptCameraAlgo_GetScriptObj`.
    const ALGO_SCRIPT_OBJ: u32 = 0x14;
    /// The script camera's (`cScriptObjCamera`) weight, where the fixture writes it raw.
    const SCRIPT_OBJ_PROGRESS: u32 = 0x18;
    /// One script camera per node (`cScriptObjCamera` is 0x80 bytes).
    const SCRIPT_STRIDE: u32 = 0x80;
    /// The gate word of this unit's fakes (the real bodies run when it is off) and where the
    /// wrappers store `v0` / `f0`.
    const GATE: u32 = DATA + 0x4720;
    const MAGIC: u32 = 0x5e32_0003;
    /// This unit's private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const FIX: u32 = DATA + 0x174_0000;
    const RES: u32 = FIX + 0x0;
    const RESF: u32 = FIX + 0x4;

    // The fixtures (all inside the private range).
    const CTOR_THIS: u32 = FIX + 0x1000;
    const VIEW_OUT: u32 = FIX + 0x1100;
    const VIEW_CAM: u32 = FIX + 0x1200;
    const WOBBLE_DATA: u32 = FIX + 0x1400;
    const PHASE_ANS: u32 = FIX + 0x1420;
    const MAT_JOURNAL: u32 = FIX + 0x1500;
    const RESET_THIS: u32 = FIX + 0x1800;
    const RESET_VT: u32 = FIX + 0x1900;
    const DTOR_THIS: u32 = FIX + 0x1a00;
    const WRAP_ANGLE: u32 = FIX + 0x1b00;
    const UPD_CTRL: u32 = FIX + 0x2000;
    const UPD_LIST: u32 = FIX + 0x2080;
    const UPD_NODES: u32 = FIX + 0x2100;
    const UPD_ALGOS: u32 = FIX + 0x2300;
    const UPD_SCRIPTS: u32 = FIX + 0x2500;
    const UPD_VTS: u32 = FIX + 0x2700;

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

    fn fc(x: f32) -> FpuF32 {
        FpuF32::from_f32(x)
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

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), then
    /// `fix`; the gated fakes answer deterministically for this machine.
    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            old,
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e32_0003 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gated {
        ($($name:ident $shard:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body
                }
            )*
        };
    }

    gated! {
        fake_script_camera_algo_ctor s02 f_00169418__generated |c| {
            answer(c, 0);
        };
        fake_camera_wobble_init s01 f_0015fff0__generated |c| {
            answer(c, 0);
        };
        fake_camera_wobble_get_offset s01 f_00160228__generated |c| {
            let out = c.g[A0][0] as u32;
            let q = c.bus.read128(WOBBLE_DATA);
            c.bus.write128(out, q);
            answer(c, 0);
        };
        fake_camera_wobble_phase s01 f_001603f0__generated |c| {
            c.f[0] = c.bus.read32(PHASE_ANS);
            answer(c, 0);
        };
        fake_math_sin_cos s10 f_0031be50__generated |c| {
            let x = FpuF32(c.f[12]);
            let sin = x * fc(0.75) - fc(0.125);
            let cos = x * fc(0.5) + fc(0.25);
            let sp = c.g[A0][0] as u32;
            let cp = c.g[A1][0] as u32;
            c.bus.write32(sp, sin.0);
            c.bus.write32(cp, cos.0);
            answer(c, 0);
        };
        fake_mat4_to_pos_quat s10 f_0031b748__generated |c| {
            let m = c.g[A1][0] as u32;
            for i in 0..4u32 {
                let q = c.bus.read128(m + 0x10 * i);
                c.bus.write128(MAT_JOURNAL + 0x10 * i, q);
            }
            answer(c, 0);
        };
        fake_builtin_delete s10 f_00317e50__generated |c| {
            answer(c, 0);
        };
        fake_algorithmic_reset_impl s02 f_0016ad98__generated |c| {
            answer(c, 0);
        };
        fake_algorithmic_update_impl s02 f_0016b180__generated |c| {
            answer(c, 0);
        };
    }

    /// Hook the fakes into the override slots (once per process) and open the gate for this
    /// machine.
    fn arm(c: &mut Cpu) {
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s02::OVERRIDE_00169418),
            fake_script_camera_algo_ctor,
            prev_cell(fake_script_camera_algo_ctor),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s01::OVERRIDE_0015FFF0),
            fake_camera_wobble_init,
            prev_cell(fake_camera_wobble_init),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s01::OVERRIDE_00160228),
            fake_camera_wobble_get_offset,
            prev_cell(fake_camera_wobble_get_offset),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s01::OVERRIDE_001603F0),
            fake_camera_wobble_phase,
            prev_cell(fake_camera_wobble_phase),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_0031BE50),
            fake_math_sin_cos,
            prev_cell(fake_math_sin_cos),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_0031B748),
            fake_mat4_to_pos_quat,
            prev_cell(fake_mat4_to_pos_quat),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
            fake_builtin_delete,
            prev_cell(fake_builtin_delete),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s02::OVERRIDE_0016AD98),
            fake_algorithmic_reset_impl,
            prev_cell(fake_algorithmic_reset_impl),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s02::OVERRIDE_0016B180),
            fake_algorithmic_update_impl,
            prev_cell(fake_algorithmic_update_impl),
        );
        c.bus.write32(GATE, MAGIC);
    }

    // --- GetView fixtures. ---------------------------------------------------------------------

    /// The boot-time matrices and axes, the wobble vector and phase, and a script camera/out.
    fn view_fixture(c: &mut Cpu, r: &mut Rng) {
        for i in 0..4u32 {
            rq(c, r, IDENTITY_MAT + 0x10 * i);
        }
        rq(c, r, AXIS_X);
        rq(c, r, AXIS_Z);
        rq(c, r, AXIS_Y);
        for i in 0..4u32 {
            put32(c, WOBBLE_DATA + 4 * i, rf(r));
        }
        put32(c, PHASE_ANS, rf(r));
        fill(c, r, VIEW_CAM, 0xa0 / 4);
        rq(c, r, VIEW_CAM + CAM_POSITION);
        put32(c, VIEW_CAM + CAM_ANGLE_PITCH, rf(r));
        put32(c, VIEW_CAM + CAM_ANGLE_A, rf(r));
        put32(c, VIEW_CAM + CAM_ANGLE_B, rf(r));
        fill(c, r, VIEW_OUT, 0x40 / 4);
        args(c, &[VIEW_OUT, VIEW_CAM]);
    }

    /// Both GetView bodies are straight-line and make all six calls: wobble offset, wobble
    /// phase, `Math_SinCos` three times, and `Mat4_ToPosQuat` (whose matrix is journaled).
    /// Branches reached: none (straight-line). Unreached: none.
    #[test]
    fn subject_script_camera_algo_get_view_boundary() {
        store_v0!(old, ssx3_ee::s02::f_0016a868__generated);
        store_v0!(typed, a_subject_script_camera_get_view);
        run(old, typed, 0x0016_a868, SEEDS, &|c, r, _| {
            view_fixture(c, r);
        });
    }

    /// Construct the algorithmic script camera: fill the object with random words, seed the
    /// default state quad, and check the base constructor and wobble init arguments/writes.
    /// Branches reached: none (straight-line). Unreached: none.
    #[test]
    fn algorithmic_script_camera_algo_ctor_boundary() {
        store_v0!(old, ssx3_ee::s02::f_0016ad38__generated);
        store_v0!(typed, a_algorithmic_script_camera_algo_ctor);
        run(old, typed, 0x0016_ad38, SEEDS, &|c, r, _| {
            rq(c, r, DEFAULT_STATE_QUAD);
            fill(c, r, CTOR_THIS, 0x80 / 4);
            args(c, &[CTOR_THIS]);
        });
    }

    /// The virtual reset slot: a random signed `this` delta, the real slot implementation
    /// 0x16ad98 faked, and a random incoming `a1` that the reset must set to zero.
    /// Branches reached: none (straight-line). Unreached: none.
    #[test]
    fn algorithmic_script_camera_algo_reset_boundary() {
        run(
            ssx3_ee::s02::f_0016b150__generated,
            a_algorithmic_script_camera_algo_reset,
            0x0016_b150,
            SEEDS,
            &|c, r, _| {
                fill(c, r, RESET_THIS, 0x40 / 4);
                fill(c, r, RESET_VT, 0x40 / 4);
                let delta = (r.next_u32() as i16 as i32 & !3) as u32;
                c.bus.write16(RESET_VT + VT_RESET, delta as u16);
                c.bus.write32(RESET_VT + VT_RESET + 4, 0x0016_ad98);
                put32(c, RESET_THIS + ALGO_VTABLE, RESET_VT);
                args(c, &[RESET_THIS, r.next_u32()]);
            },
        );
    }

    /// The other GetView body: same straight-line body and call sequence.
    /// Branches reached: none (straight-line). Unreached: none.
    #[test]
    fn algorithmic_script_camera_algo_get_view_boundary() {
        store_v0!(old, ssx3_ee::s02::f_0016b7b8__generated);
        store_v0!(typed, a_algorithmic_script_camera_get_view);
        run(old, typed, 0x0016_b7b8, SEEDS, &|c, r, _| {
            view_fixture(c, r);
        });
    }

    /// Branches reached: flags bit 0 clear (no call) and set (one `operator delete` call,
    /// including negative patterns); any `this` pointer. Unreached: none.
    #[test]
    fn camera_trigger_list_dtor_boundary() {
        run(
            ssx3_ee::s02::f_0016bef8__generated,
            a_camera_trigger_list_dtor,
            0x0016_bef8,
            SEEDS,
            &|c, r, _| {
                let this = pick(r, &[0, DTOR_THIS, 0xffff_fff0]);
                let extra = r.next_u32() & !1;
                let flags = pick(r, &[0, 1, 2, 3, 0xffff_ffff, extra]);
                args(c, &[this, flags]);
            },
        );
    }

    /// Branches reached: the fractional correction `f0 < trunc(f0)` taken and not, and the
    /// final clamp `low <= wrapped` taken and not; GP-relative constants are seeded at the
    /// real `gp - off` locations. Unreached: none.
    #[test]
    fn math_wrap_angle_clamp_half_pi_boundary() {
        store_f0!(old, ssx3_ee::s02::f_0016bd30__generated);
        store_f0!(typed, a_math_wrap_angle_clamp_half_pi);
        run(old, typed, 0x0016_bd30, SEEDS, &|c, r, seed| {
            let (scale, input) = match seed % 4 {
                0 => (4.0f32, 0.25f32),
                1 => (4.0, -0.25),
                2 => (-4.0, 0.25),
                _ => (-4.0, -0.25),
            };
            let k = pickf(r, &[1.0, 0.5, 2.0]);
            let low = if (seed / 4) % 2 == 0 { -1.0f32 } else { 1.0f32 };
            let limit = pickf(r, &[0.75, -0.25, 10.0]);
            put32(c, GAME_GP - 0x6470, scale.to_bits());
            put32(c, GAME_GP - 0x646c, k);
            put32(c, GAME_GP - 0x6468, low.to_bits());
            put32(c, GAME_GP - 0x6464, limit);
            put32(c, WRAP_ANGLE, input.to_bits());
            args(c, &[WRAP_ANGLE]);
        });
    }

    /// The controller update: zero to four nodes; each node's script object has progress
    /// inside the range (no clamp), negative (the clamp branch) or outside. Each algorithm's
    /// update slot points at the real implementation 0x16b180 (faked) with a random signed
    /// delta; `GetScriptObj` (0x1694b0) runs its real leaf body. Branches reached: empty list,
    /// non-empty list, weight > 1 clamped and not clamped. Unreached: the event-delivery
    /// branch (the fixture keeps `next_event` past the budget; native code does not charge
    /// cycles or deliver events in this loop).
    #[test]
    fn script_cam_controller_update_boundary() {
        run(
            ssx3_ee::s02::f_00169368__generated,
            a_script_cam_controller_update,
            0x0016_9368,
            SEEDS,
            &|c, r, seed| {
                fill(c, r, UPD_CTRL, 0x80 / 4);
                fill(c, r, UPD_LIST, 0x20 / 4);
                fill(c, r, UPD_NODES, 4 * 0x40 / 4);
                fill(c, r, UPD_ALGOS, 4 * 0x40 / 4);
                fill(c, r, UPD_SCRIPTS, 4 * SCRIPT_STRIDE / 4);
                fill(c, r, UPD_VTS, 4 * 0x40 / 4);
                put32(c, UPD_CTRL + CTRL_LIST, UPD_LIST);
                let nodes = seed % 5;
                put32(c, UPD_LIST, if nodes == 0 { 0 } else { UPD_NODES });
                for i in 0..nodes {
                    let node = UPD_NODES + 0x40 * i;
                    let algo = UPD_ALGOS + 0x40 * i;
                    let script = UPD_SCRIPTS + SCRIPT_STRIDE * i;
                    let vt = UPD_VTS + 0x40 * i;
                    let delta = (r.next_u32() as i16 as i32 & !3) as u32;
                    c.bus.write16(vt + VT_UPDATE, delta as u16);
                    c.bus.write32(vt + VT_UPDATE + 4, 0x0016_b180);
                    put32(c, algo + ALGO_VTABLE, vt);
                    put32(c, algo + ALGO_SCRIPT_OBJ, script);
                    put32(c, node + NODE_ALGO, algo);
                    put32(
                        c,
                        node + NODE_NEXT,
                        if i + 1 < nodes { node + 0x40 } else { 0 },
                    );
                    let progress = match r.next_u32() % 4 {
                        0 => 0.5f32.to_bits(),
                        1 => (-2.0f32).to_bits(), // 3p^2 - 2p^3 = 28 > 1: clamp
                        2 => 1.5f32.to_bits(),
                        _ => rf(r),
                    };
                    put32(c, script + SCRIPT_OBJ_PROGRESS, progress);
                    // Half the seeds: the script cameras are live typed objects with wrong
                    // bytes behind them.
                    if (seed / 5) % 2 == 1 {
                        crate::difftest::adopt_stale::<ScriptObjCamera>(c, script);
                    }
                }
                args(c, &[UPD_CTRL]);
            },
        );
    }
}
