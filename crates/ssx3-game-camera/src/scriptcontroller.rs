//! `src/camera/script/scriptcontroller.cpp`, native (`docs/plans/single-loop.md`, cluster n32,
//! list `list-n32-camera-scriptcontroller-1`): the script camera controller and the manual and
//! target script camera algorithms (constructors, resets, update and view).
//!
//! The controller's pair of script camera pointers is typed (`ScriptCameras`), and so is the
//! script camera object (`cScriptObjCamera`,
//! [`ScriptObjCamera`](ssx3_game_base::script_engine::ScriptObjCamera): its algorithm, camera
//! entity, base transform and rotations). The controller itself, its algorithm list, the script
//! camera algorithms and the entity cameras stay in guest RAM. The boundary oracle compares the
//! float arguments (`f12`, `f13`) at every call, including calls that leave them unchanged.
//!
//! Floats: FPU arithmetic goes through [`FpuF32`] in the old operation order, the VU0 macro code
//! (vector add / subtract / scale by a register, the matrix-vector product) through [`VuF32`]
//! lane by lane in the old instruction order. The manual update's inline atan2 keeps the old
//! branch structure and calls `0x31c228` where the old body does; the target `ResetForRider`s
//! keep the 64-bit callee-saved register values where the old bodies did not overwrite them.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops, stack frames
//! (the buffers `get_view`'s callees fill or read are lent guest memory, `scratch::lend`), VU0 register and accumulator leftovers, FCC leftovers
//! and the scratch values the old bodies left in registers.

use crate::abi::set_ret;
use crate::call::{Unwound, gcall};
use crate::ps2f::{FpuF32, VuF32, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::{GameCamera, GameModule};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::script_engine::read_script_obj_camera;
use ssx3_game_base::view_man::view_camera;

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

#[cfg(test)]
const MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
/// The script object constructor, register and unregister.
const SCRIPT_OBJ_CTOR: u32 = 0x0027_d5e8;
const SCRIPT_OBJ_REGISTER: u32 = 0x0028_3298;
const SCRIPT_OBJ_UNREGISTER: u32 = 0x0028_32d8;
/// `CameraAlgorithm_DefaultFov()`, `ScriptCameraAlgo_ctor(this)`, `CameraWobble_Init(this)`.
const DEFAULT_FOV: u32 = 0x0016_7e30;
/// The manual track and key block queries.
const SCRIPT_CAM_KEY: u32 = 0x0027_c098;
const SCRIPT_CAM_TRACK: u32 = 0x0027_c0f0;
/// `Math_Atan(x)` (`f12` in, `f0` out).
const MATH_ATAN: u32 = 0x0031_c228;

// --- Guest data. -------------------------------------------------------------------------------

/// The value of `gp` the game runs with (globals are addressed relative to it).
const GP_BASE: u32 = 0x004a_30f0;
/// The SSXApp pointer (`gp - 0x848`), its game (`+0x84`) and the camera list.
const SSX_APP: u32 = GP_BASE - 0x848;
const APP_GAME: u32 = 0x84;
#[cfg(test)]
const GAME_CAMERAS: u32 = 0x84;
/// The boot-time identity matrix and world axes.
const IDENTITY_MAT: u32 = 0x004f_f1a0;
const AXIS_X: u32 = 0x004f_f140;
const AXIS_Z: u32 = 0x004f_f150;
const AXIS_Y: u32 = 0x004f_f160;
const DEFAULT_AXIS: u32 = 0x004f_f130;
/// The class vtables, `0x460000` minus their offsets in the image.
const VTABLE_BASE: u32 = 0x0046_0000;
const SCRIPT_CONTROLLER_VTABLE: u32 = VTABLE_BASE - 0x3bd8;
const SCRIPT_ALGORITHM_VTABLE: u32 = VTABLE_BASE - 0x3748;
const SCRIPT_ALGORITHM_BASE_VTABLE: u32 = VTABLE_BASE - 0x4220;
const MANUAL_ALGORITHM_VTABLE: u32 = VTABLE_BASE - 0x37b0;
const TARGET_ALGORITHM_VTABLE: u32 = VTABLE_BASE - 0x3818;
const ARRAY_ALLOC_TAG: u32 = VTABLE_BASE - 0x4178;
const SCRIPT_OBJECT_ALLOC_TAG: u32 = VTABLE_BASE - 0x4160;
const SCRIPT_ALGORITHM_TAG: u32 = 0x55;
const MANUAL_ALGORITHM_TAG: u32 = 0x56;
const TARGET_ALGORITHM_TAG: u32 = 0x57;

// The controller.
const CTRL_LIST: u32 = 0x8;
const CTRL_ACTIVE: u32 = 0x18;
const CTRL_SCRIPT_OBJECTS: u32 = 0x1c;
const CTRL_VTABLE: u32 = 0x14;
// The algorithm list: head node and count. A node holds its key/algo at +0, its next at +0x14.
const LIST_HEAD: u32 = 0x0;
const LIST_COUNT: u32 = 0x4;
const NODE_KEY: u32 = 0x0;
const NODE_NEXT: u32 = 0x14;
/// The script camera algorithm header: the vtable (`+0x10`), tag (`+0xc`), script object
/// (`+0x14`), and the manual/target fields.
const ALGO_VTABLE: u32 = 0x10;
const ALGO_TAG: u32 = 0xc;
const ALGO_SCRIPT_OBJ: u32 = 0x14;
const ALGO_ROLL: u32 = 0x0;
const ALGO_KEY0: u32 = 0x4;
const ALGO_KEY1: u32 = 0x8;
const ALGO_POS: u32 = 0x20;
const ALGO_TARGET: u32 = 0x30;
const ALGO_ANGLE_X: u32 = 0x40;
const ALGO_ANGLE_Y: u32 = 0x44;
const ALGO_ANGLE_Z: u32 = 0x48;
const ALGO_OX: u32 = 0x4c;
const ALGO_IN_X: u32 = 0x58;
const ALGO_IN_PITCH: u32 = 0x64;
const ALGO_IN_ROLL: u32 = 0x68;
const ALGO_JITTER_POS: u32 = 0x6c;
const ALGO_JITTER_ROLL: u32 = 0x70;
const ALGO_WOBBLE: u32 = 0x74;
/// The entity camera's (`cScriptEntityCamera`, raw) script entity.
const CAMERA_ENTITY_CAMERA: u32 = 0x8;
const CAMERA_POSITION: u32 = 0x30;
const CAMERA_ANGLE_X: u32 = 0x40;
const CAMERA_ANGLE_Y: u32 = 0x44;
const CAMERA_ANGLE_Z: u32 = 0x48;
/// The manual camera's input constants in `.lit4`.
const LIT_DEG_TO_RAD: u32 = 0x6544;
const LIT_ATAN_A: u32 = 0x6540;
const LIT_ATAN_B: u32 = 0x653c;
const LIT_ATAN_C: u32 = 0x6538;
const LIT_ATAN_D: u32 = 0x6534;
const LIT_ATAN_E: u32 = 0x6530;
const LIT_ATAN_F: u32 = 0x652c;
const LIT_ATAN_G: u32 = 0x6528;
const LIT_ATAN_H: u32 = 0x6524;
/// The default FOV constant of `ScriptCameraAlgo_ctor` (`gp - 0x6548`).
const LIT_DEFAULT_FOV: u32 = 0x6548;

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

fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

fn rdq4(c: &mut Cpu, a: u32) -> [V4; 4] {
    [
        rdq(c, a),
        rdq(c, a + 0x10),
        rdq(c, a + 0x20),
        rdq(c, a + 0x30),
    ]
}

/// `vadd.xyzw` / `vsub.xyzw`.
fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

/// One result row of the VU0 macro product `rows * v` (`mula` / `madda` / `madda` / `madd`),
/// lane by lane in the old instruction order.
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

/// The four rows of `m * rot` (each row of the result is `m * rot[j]`).
fn rotate_matrix(m: &[V4; 4], rot: &[V4; 4]) -> [V4; 4] {
    [
        vecmat(m, rot[0]),
        vecmat(m, rot[1]),
        vecmat(m, rot[2]),
        vecmat(m, rot[3]),
    ]
}

/// The axis-angle rotation matrix of the old bodies: `t = 1 - cos`, rows of three with zero w
/// lanes and row 3 = `(0, 0, 0, 1)`. Also returns `sin * ax` and `sin * az`, the two values the
/// old body leaves in `f12`/`f13` after the rotation.
fn axis_rotation(
    sin: FpuF32,
    cos: FpuF32,
    ax: FpuF32,
    ay: FpuF32,
    az: FpuF32,
) -> ([V4; 4], FpuF32, FpuF32) {
    let t = FpuF32::ONE - cos;
    let tz = t * az;
    let tx = t * ax;
    let ty = t * ay;
    let sz = sin * az;
    let sx_ = sin * ax;
    let sy = sin * ay;
    let tzz = tz * az;
    let txz = tx * az;
    let tzx = tz * ax;
    let txx = tx * ax;
    let tyz = ty * az;
    let tyx = ty * ax;
    let tzy = tz * ay;
    let txy = tx * ay;
    let tyy = ty * ay;
    let z = VuF32::ZERO;
    (
        [
            [vu(txx + cos), vu(tyx - sz), vu(tzx + sy), z],
            [vu(txy + sz), vu(tyy + cos), vu(tzy - sx_), z],
            [vu(txz - sy), vu(tyz + sx_), vu(tzz + cos), z],
            [z, z, z, VuF32::ONE],
        ],
        sx_,
        sz,
    )
}

/// `fSinCos(&sin, &cos)` with the angle already in `f12`: the results come back through two
/// lent guest words, read once. Returns (sin, cos).
pub(crate) fn sin_cos(c: &mut Cpu) -> R<(FpuF32, FpuF32)> {
    lend(c, 0x10, |c, at| -> R<(FpuF32, FpuF32)> {
        ssx3_game_util::math_sincos::call_sin_cos(c, at, at + 4, c.f[12])?;
        Ok((rdf(c, at), rdf(c, at + 4)))
    })
}

/// `CameraWobble_GetOffset(&offset, wobble)` (angles in `f12`, `f13`): the quad it fills, lent
/// and read once.
pub(crate) fn wobble_offset(c: &mut Cpu, wobble: u32) -> R<V4> {
    lend(c, 0x10, |c, at| -> R<V4> {
        crate::camera::call_camera_wobble_get_offset(c, at, wobble, c.f[12], c.f[13])?;
        Ok(rdq(c, at))
    })
}

/// `Mat4_ToPosQuat(out, &m)`: the matrix is read through a pointer, so it is lent guest memory.
pub(crate) fn mat4_to_pos_quat(c: &mut Cpu, out: u32, m: &[V4; 4]) -> R<()> {
    lend(c, 0x40, |c, at| -> R<()> {
        for (i, row) in m.iter().enumerate() {
            wrq(c, at + 0x10 * i as u32, *row);
        }
        ssx3_game_bx::matrix_math::call_to_pos_quat(c, out, at)?;
        Ok(())
    })
}

/// The inline `atan2(y, x)` of the manual update: zero/division branches, the `0x31c228` call
/// on the non-zero x path and the four `.lit4` sign corrections.
fn atan2_ps2(
    c: &mut Cpu,
    y: FpuF32,
    x: FpuF32,
    k_neg_zero: u32,
    k_pos_zero: u32,
    k_add: u32,
    k_sub: u32,
) -> R<FpuF32> {
    let zero = FpuF32::ZERO;
    if !x.eq_s(zero) {
        let q = y.div(x);
        c.f[12] = q.0;
        gcall(c, MATH_ATAN, NO_ARGS)?;
        let at = FpuF32(c.f[0]);
        if !x.lt(zero) {
            return Ok(at);
        }
        if zero.lt(y) {
            Ok(at + lit(c, k_add))
        } else {
            Ok(at - lit(c, k_sub))
        }
    } else if y.eq_s(zero) {
        Ok(y)
    } else if !zero.le(y) {
        Ok(lit(c, k_neg_zero))
    } else {
        Ok(lit(c, k_pos_zero))
    }
}

// --- ScriptCamController. ----------------------------------------------------------------------

const SCRIPT_CAMERAS: usize = 2;

ssx3_ee_rt::guest_struct! {
    /// The controller's `ScriptObjCamArray`, kept until both cameras are deleted.
    struct ScriptCameras: 8 {
        0 => slots: [u32; SCRIPT_CAMERAS],
    }
}

fn script_camera(c: &mut Cpu, controller: u32, index: usize) -> u32 {
    let array = rd32(c, controller + CTRL_SCRIPT_OBJECTS);
    c.read_object::<ScriptCameras, _>(array, |pair| pair.slots[index])
}

/// `ScriptCamController* ScriptCamController_ctor(this, info, script)` (0x168fe8): construct the
/// camera controller and allocate its two script object slots (`+0x1c`), each a script camera
/// bound to the script handle.
pub fn script_cam_controller_ctor(c: &mut Cpu, this: u32, info: u32, script: u32) -> R<u32> {
    crate::cameracontroller::call_cam_controller_ctor(c, this, script)?;
    wr32(c, this + CTRL_VTABLE, SCRIPT_CONTROLLER_VTABLE);
    wr32(c, this, 3);
    let array = ssx3_game_mem::allocate::call_operator_new_named_a(
        c,
        ScriptCameras::SIZE,
        ARRAY_ALLOC_TAG,
        0,
        0,
    )?;
    wr32(c, this + CTRL_SCRIPT_OBJECTS, array);
    // On allocation failure the original still accesses the two words at zero.
    // Use a temporary view there, never a live object.
    if array != 0 {
        c.object::<ScriptCameras>(array);
    }
    for i in 0..SCRIPT_CAMERAS {
        // The original takes the slot's address before these calls.
        let base = rd32(c, this + CTRL_SCRIPT_OBJECTS);
        let buf = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
            c,
            0x80,
            SCRIPT_OBJECT_ALLOC_TAG,
            0,
            0,
        )?;
        let obj = gcall(c, SCRIPT_OBJ_CTOR, [buf, info])?;
        c.with_view::<ScriptCameras, _>(base, |pair| pair.slots[i] = obj);
        let elem = script_camera(c, this, i);
        gcall(c, SCRIPT_OBJ_REGISTER, [elem])?;
    }
    wr32(c, this + CTRL_ACTIVE, 0);
    Ok(this)
}

/// `ScriptCamController::~ScriptCamController(this, flags)` (0x1690d0): install the class
/// vtable, unregister and delete the two script objects, free the object array, then run the
/// base destructor.
pub fn script_cam_controller_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    wr32(c, this + CTRL_VTABLE, SCRIPT_CONTROLLER_VTABLE);
    for i in 0..SCRIPT_CAMERAS {
        let camera = script_camera(c, this, i);
        gcall(c, SCRIPT_OBJ_UNREGISTER, [camera])?;
        // Unregister calls into the script engine. Read the slot again for deletion.
        let elem = script_camera(c, this, i);
        if elem != 0 {
            let vt = rd32(c, elem.wrapping_add(0xc));
            let delta = c.lh(vt.wrapping_add(0x8)) as u32;
            let func = rd32(c, vt.wrapping_add(0xc));
            gcall(c, func, [elem.wrapping_add(delta), 3])?;
        }
    }
    let array = rd32(c, this + CTRL_SCRIPT_OBJECTS);
    if array != 0 {
        ssx3_game_mem::delete::call_ea_mem_free_a(c, array)?;
    }
    crate::cameracontroller::call_cam_controller_dtor(c, this, flags)?;
    Ok(())
}

/// `void ScriptCamController_StopScriptCamera(this, cam)` (0x1692d8): walk the algorithm list
/// for the entry whose algorithm is the script camera's (`cam->mpCameraAlgorithm`), remove it,
/// and clear the active flag when the list becomes empty. Returns the list count word the old
/// body leaves in `v0`.
pub fn script_cam_controller_stop_script_camera(c: &mut Cpu, this: u32, cam: u32) -> R<u32> {
    if rd32(c, this + CTRL_ACTIVE) == 0 {
        return Ok(0);
    }
    let list = rd32(c, this + CTRL_LIST);
    let mut node = rd32(c, list + LIST_HEAD);
    if node != 0 {
        let key = read_script_obj_camera(c, cam, |o| o.algorithm);
        while node != 0 {
            if rd32(c, node + NODE_KEY) == key {
                crate::cameraalgolist::call_algorithm_list_remove(c, list, node)?;
                break;
            }
            node = rd32(c, node + NODE_NEXT);
        }
    }
    let count = rd32(c, list + LIST_COUNT);
    if (count as i32) <= 0 {
        wr32(c, this + CTRL_ACTIVE, 0);
    }
    Ok(count)
}

/// `void ScriptCamController_PushAlgorithm(this, algo, arg)` (0x169340): push `algo` onto the
/// list at `+8` with blend `1.0f`; the old body forwards the incoming `a2` as the list node's
/// `arg` (the caller passes 1) and the blend in `f12`.
pub fn script_cam_controller_push_algorithm(c: &mut Cpu, this: u32, algo: u32, arg2: u32) -> R<()> {
    let list = rd32(c, this + CTRL_LIST);
    crate::cameraalgolist::call_algorithm_list_push(c, list, algo, arg2, FpuF32::ONE.0)?;
    Ok(())
}

// --- ScriptCameraAlgo. -------------------------------------------------------------------------

/// `ScriptCameraAlgo* ScriptCameraAlgo_ctor(this)` (0x169418): default FOV, camera constants and
/// the rider's camera control index.
pub fn script_camera_algo_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    wr32(c, this + ALGO_VTABLE, SCRIPT_ALGORITHM_BASE_VTABLE);
    gcall(c, DEFAULT_FOV, NO_ARGS)?;
    let fov = FpuF32(c.f[0]);
    let far = lit(c, LIT_DEFAULT_FOV);
    wr32(c, this + ALGO_TAG, SCRIPT_ALGORITHM_TAG);
    wr32(c, this + ALGO_VTABLE, SCRIPT_ALGORITHM_VTABLE);
    wrf(c, this, fov);
    wrf(c, this + 4, FpuF32(0x4120_0000));
    wrf(c, this + 8, far);
    wr32(c, this + 0x14, 0);
    let app = rd32(c, SSX_APP);
    let game = rd32(c, app.wrapping_add(APP_GAME));
    let cams = c.read_object::<GameModule, _>(game, |g| g.view_man);
    let first = view_camera(c, cams, 0);
    let index = c.read_object::<GameCamera, _>(first, |g| g.script_controller);
    wr32(c, this + 0x18, index);
    let axis = rdq(c, DEFAULT_AXIS);
    wrq(c, this + 0x20, axis);
    Ok(this)
}

/// `ManualScriptCameraAlgo* ManualScriptCameraAlgo_ctor(this)` (0x1694b8): base algorithm
/// constructor, manual vtable, wobble init and the manual default axis.
pub fn manual_script_camera_algo_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    call_script_camera_algo_ctor(c, this)?;
    wr32(c, this + ALGO_VTABLE, MANUAL_ALGORITHM_VTABLE);
    crate::camera::call_camera_wobble_init(c, this + ALGO_WOBBLE)?;
    wr32(c, this + ALGO_TAG, MANUAL_ALGORITHM_TAG);
    let axis = rdq(c, DEFAULT_AXIS);
    wrq(c, this + ALGO_TARGET, axis);
    wr32(c, this + ALGO_ANGLE_Y, 0);
    wr32(c, this + ALGO_ANGLE_Z, 0);
    wr32(c, this + ALGO_ANGLE_X, 0);
    Ok(this)
}

/// `void *ScriptCameraAlgo_ResetForRider(this)` (0x169518, 0x169d58): call the algorithm's `v05`
/// virtual method (`vtable+0x28` delta, `+0x2c` function).
fn script_camera_algo_reset_for_rider(c: &mut Cpu, this: u32) -> R<()> {
    let vt = rd32(c, this + ALGO_VTABLE);
    let delta = c.lh(vt.wrapping_add(0x28)) as u32;
    let func = rd32(c, vt.wrapping_add(0x2c));
    gcall(c, func, [this.wrapping_add(delta)])?;
    Ok(())
}

pub fn manual_script_camera_algo_reset_for_rider(c: &mut Cpu, this: u32) -> R<()> {
    script_camera_algo_reset_for_rider(c, this)
}

/// `void *ScriptCameraAlgo_Reset(this)` (0x169540, 0x169d80): call the algorithm's `v03`
/// virtual method (`vtable+0x18` delta, `+0x1c` function) with `a1 = 0`.
fn script_camera_algo_reset(c: &mut Cpu, this: u32) -> R<()> {
    let vt = rd32(c, this + ALGO_VTABLE);
    let delta = c.lh(vt.wrapping_add(0x18)) as u32;
    let func = rd32(c, vt.wrapping_add(0x1c));
    gcall(c, func, [this.wrapping_add(delta)])?;
    Ok(())
}

pub fn manual_script_camera_algo_reset(c: &mut Cpu, this: u32) -> R<()> {
    script_camera_algo_reset(c, this)
}

/// `void ManualScriptCameraAlgo_Update(this)` (0x169570): take the track key and offset, place
/// the target and the eye through the script matrix, derive the two angles from their
/// difference (inline `atan2` with its `0x31c228` calls) and update the two jitters.
pub fn manual_script_camera_algo_update(c: &mut Cpu, this: u32) -> R<()> {
    let script = rd32(c, this + ALGO_SCRIPT_OBJ);
    let entity = read_script_obj_camera(c, script, |o| o.camera_entity);
    let cam = rd32(c, entity.wrapping_add(CAMERA_ENTITY_CAMERA));
    let key = gcall(c, SCRIPT_CAM_KEY, [cam])?;
    let k0 = rdf(c, key);
    // The script camera whose base transform places the target and the eye.
    let script = rd32(c, this + ALGO_SCRIPT_OBJ);
    wrf(c, this + ALGO_KEY0, k0);
    let k1 = rdf(c, key.wrapping_add(4));
    wrf(c, this + ALGO_KEY1, k1);
    gcall(c, SCRIPT_CAM_TRACK, [cam, this + ALGO_OX])?;

    let roll = rdf(c, this + ALGO_IN_ROLL);
    let deg = lit(c, LIT_DEG_TO_RAD);
    let ox = rdf(c, this + ALGO_OX);
    let oy = rdf(c, this + ALGO_OX + 4);
    let roll = roll * deg;
    let oz = rdf(c, this + ALGO_OX + 8);
    let one = FpuF32::ONE;
    wrf(c, this + ALGO_ROLL, roll);
    wrq(c, this + ALGO_TARGET, [vu(ox), vu(oy), vu(oz), vu(one)]);
    let rows = read_script_obj_camera(c, script, |o| o.base_transform).map(lanes);
    let target = vecmat(&rows, rdq(c, this + ALGO_TARGET));
    let in_pitch = rdf(c, this + ALGO_IN_PITCH);
    wrq(c, this + ALGO_TARGET, target);

    let pitch = in_pitch * deg;
    let script = rd32(c, this + ALGO_SCRIPT_OBJ);
    let in_x = rdf(c, this + ALGO_IN_X);
    let rot = FpuF32::from_f32(read_script_obj_camera(c, script, |o| o.base_rot_x));
    let in_y = rdf(c, this + ALGO_IN_X + 4);
    let pitch = pitch + rot;
    let in_z = rdf(c, this + ALGO_IN_X + 8);
    wrf(c, this + ALGO_ANGLE_X, pitch);
    let pos = vecmat(&rows, [vu(in_x), vu(in_y), vu(in_z), vu(one)]);
    wrq(c, this + ALGO_POS, pos);

    let pos_q = rdq(c, this + ALGO_POS);
    let target_q = rdq(c, this + ALGO_TARGET);
    let d = vsub(pos_q, target_q);
    let dx = fp(d[0]);
    let dy = fp(d[1]);
    let dz = fp(d[2]);
    let angle1 = atan2_ps2(c, dy, dx, LIT_ATAN_A, LIT_ATAN_B, LIT_ATAN_C, LIT_ATAN_D)?;
    wrf(c, this + ALGO_ANGLE_Y, angle1);
    let h = (dx * dx + dy * dy).sqrt();
    let angle2 = atan2_ps2(c, dz, h, LIT_ATAN_E, LIT_ATAN_F, LIT_ATAN_G, LIT_ATAN_H)?;
    c.f[12] = rdf(c, this + ALGO_JITTER_POS).0;
    wrf(c, this + ALGO_ANGLE_Z, angle2);
    crate::camera::call_camera_wobble_update_target(c, this + ALGO_WOBBLE, c.f[12])?;
    let roll = rdf(c, this + ALGO_JITTER_ROLL).0;
    crate::camera::call_camera_wobble_update_roll(c, this + ALGO_WOBBLE, roll)?;
    Ok(())
}

/// `void *ManualScriptCameraAlgo_GetView(out, cam)` (0x169828): identity translated by the
/// camera position plus the wobble offset, rotated about the X/Z/Y world axes, converted to the
/// pose at `out` by `Mat4_ToPosQuat`. Returns `out`.
pub fn manual_script_camera_get_view(c: &mut Cpu, out: u32, cam: u32) -> R<u32> {
    let wobble = cam.wrapping_add(ALGO_WOBBLE);
    let mut m = rdq4(c, IDENTITY_MAT);
    c.f[13] = rdf(c, cam + CAMERA_ANGLE_Z).0;
    c.f[12] = rdf(c, cam + CAMERA_ANGLE_Y).0;
    let offset = wobble_offset(c, wobble)?;
    let pos = vadd(rdq(c, cam + CAMERA_POSITION), offset);
    let moved = vecmat(&m, pos);
    m[3] = moved;

    crate::camera_shake::call_wobble_angle(c, wobble)?;
    let phase = FpuF32(c.f[0]);
    let pitch = rdf(c, cam + CAMERA_ANGLE_X) + phase;
    c.f[12] = pitch.0;
    let (sin, cos) = sin_cos(c)?;
    let ax = rdf(c, AXIS_X);
    let ay = rdf(c, AXIS_X + 4);
    let az = rdf(c, AXIS_X + 8);
    let (r1, _, f13_1) = axis_rotation(sin, cos, ax, ay, az);
    m = rotate_matrix(&m, &r1);

    let roll = rdf(c, cam + CAMERA_ANGLE_Z);
    c.f[12] = (-roll).0;
    c.f[13] = f13_1.0;
    let (sin, cos) = sin_cos(c)?;
    let ax = rdf(c, AXIS_Z);
    let ay = rdf(c, AXIS_Z + 4);
    let az = rdf(c, AXIS_Z + 8);
    let (r2, _, f13_2) = axis_rotation(sin, cos, ax, ay, az);
    m = rotate_matrix(&m, &r2);

    let yaw = rdf(c, cam + CAMERA_ANGLE_Y);
    c.f[12] = yaw.0;
    c.f[13] = f13_2.0;
    let (sin, cos) = sin_cos(c)?;
    let ax = rdf(c, AXIS_Y);
    let ay = rdf(c, AXIS_Y + 4);
    let az = rdf(c, AXIS_Y + 8);
    let (r3, f12_3, f13_3) = axis_rotation(sin, cos, ax, ay, az);
    m = rotate_matrix(&m, &r3);
    c.f[12] = f12_3.0;
    c.f[13] = f13_3.0;
    mat4_to_pos_quat(c, out, &m)?;
    Ok(out)
}

/// `TargetScriptCameraAlgo* TargetScriptCameraAlgo_ctor(this)` (0x169cf8): base algorithm
/// constructor, target vtable, wobble init and the target default axis/tag.
pub fn target_script_camera_algo_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    call_script_camera_algo_ctor(c, this)?;
    wr32(c, this + ALGO_VTABLE, TARGET_ALGORITHM_VTABLE);
    crate::camera::call_camera_wobble_init(c, this + ALGO_WOBBLE)?;
    wr32(c, this + ALGO_TAG, TARGET_ALGORITHM_TAG);
    let axis = rdq(c, DEFAULT_AXIS);
    wrq(c, this + ALGO_TARGET, axis);
    wr32(c, this + ALGO_ANGLE_X, 0);
    wr32(c, this + ALGO_ANGLE_Y, 0);
    wr32(c, this + ALGO_ANGLE_Z, 0);
    Ok(this)
}

pub fn target_script_camera_algo_reset_for_rider(c: &mut Cpu, this: u32) -> R<()> {
    script_camera_algo_reset_for_rider(c, this)
}

pub fn target_script_camera_algo_reset(c: &mut Cpu, this: u32) -> R<()> {
    script_camera_algo_reset(c, this)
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

fn a_script_cam_controller_ctor(c: &mut Cpu) {
    adapt(c, e_script_cam_controller_ctor)
}

fn e_script_cam_controller_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_cam_controller_ctor(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )?))
}

fn a_script_cam_controller_dtor(c: &mut Cpu) {
    adapt(c, e_script_cam_controller_dtor)
}

fn e_script_cam_controller_dtor(c: &mut Cpu, a: &Args) -> Done {
    script_cam_controller_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_script_cam_controller_stop_script_camera(c: &mut Cpu) {
    adapt(c, e_script_cam_controller_stop_script_camera)
}

fn e_script_cam_controller_stop_script_camera(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_cam_controller_stop_script_camera(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_script_cam_controller_push_algorithm(c: &mut Cpu) {
    adapt(c, e_script_cam_controller_push_algorithm)
}

fn e_script_cam_controller_push_algorithm(c: &mut Cpu, a: &Args) -> Done {
    script_cam_controller_push_algorithm(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_script_camera_algo_ctor(c: &mut Cpu) {
    adapt(c, e_script_camera_algo_ctor)
}

fn e_script_camera_algo_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_camera_algo_ctor(c, a.w(0))?))
}

fn a_manual_script_camera_algo_ctor(c: &mut Cpu) {
    adapt(c, e_manual_script_camera_algo_ctor)
}

fn e_manual_script_camera_algo_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(manual_script_camera_algo_ctor(c, a.w(0))?))
}

fn a_manual_script_camera_algo_reset_for_rider(c: &mut Cpu) {
    adapt(c, e_manual_script_camera_algo_reset_for_rider)
}

fn e_manual_script_camera_algo_reset_for_rider(c: &mut Cpu, a: &Args) -> Done {
    manual_script_camera_algo_reset_for_rider(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_manual_script_camera_algo_reset(c: &mut Cpu) {
    adapt(c, e_manual_script_camera_algo_reset)
}

fn e_manual_script_camera_algo_reset(c: &mut Cpu, a: &Args) -> Done {
    manual_script_camera_algo_reset(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_manual_script_camera_algo_update(c: &mut Cpu) {
    adapt(c, e_manual_script_camera_algo_update)
}

fn e_manual_script_camera_algo_update(c: &mut Cpu, a: &Args) -> Done {
    manual_script_camera_algo_update(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_manual_script_camera_get_view(c: &mut Cpu) {
    adapt(c, e_manual_script_camera_get_view)
}

fn e_manual_script_camera_get_view(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(manual_script_camera_get_view(c, a.w(0), a.w(1))?))
}

fn a_target_script_camera_algo_ctor(c: &mut Cpu) {
    adapt(c, e_target_script_camera_algo_ctor)
}

fn e_target_script_camera_algo_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(target_script_camera_algo_ctor(c, a.w(0))?))
}

fn a_target_script_camera_algo_reset_for_rider(c: &mut Cpu) {
    adapt(c, e_target_script_camera_algo_reset_for_rider)
}

fn e_target_script_camera_algo_reset_for_rider(c: &mut Cpu, a: &Args) -> Done {
    target_script_camera_algo_reset_for_rider(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_target_script_camera_algo_reset(c: &mut Cpu) {
    adapt(c, e_target_script_camera_algo_reset)
}

fn e_target_script_camera_algo_reset(c: &mut Cpu, a: &Args) -> Done {
    target_script_camera_algo_reset(c, a.w(0))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// ScriptCameraAlgo_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_script_camera_algo_ctor(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00169418;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_script_camera_algo_ctor)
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
        let r = script_camera_algo_ctor(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptCamController_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_script_cam_controller_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00168fe8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_script_cam_controller_ctor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = script_cam_controller_ctor(c, x0, x1, x2);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptCamController_StopScriptCamera called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_script_cam_controller_stop_script_camera(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001692d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_script_cam_controller_stop_script_camera)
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
        let r = script_cam_controller_stop_script_camera(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptCamController_PushAlgorithm called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_script_cam_controller_push_algorithm(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00169340;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_script_cam_controller_push_algorithm)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = script_cam_controller_push_algorithm(c, x0, x1, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0016_8fe8,
        a_script_cam_controller_ctor,
        "ScriptCamController_ctor",
    ),
    (
        0x0016_90d0,
        a_script_cam_controller_dtor,
        "ScriptCamController_dtor",
    ),
    (
        0x0016_92d8,
        a_script_cam_controller_stop_script_camera,
        "ScriptCamController_StopScriptCamera",
    ),
    (
        0x0016_9340,
        a_script_cam_controller_push_algorithm,
        "ScriptCamController_PushAlgorithm",
    ),
    (
        0x0016_9418,
        a_script_camera_algo_ctor,
        "ScriptCameraAlgo_ctor",
    ),
    (
        0x0016_94b8,
        a_manual_script_camera_algo_ctor,
        "ManualScriptCameraAlgo_ctor",
    ),
    (
        0x0016_9518,
        a_manual_script_camera_algo_reset_for_rider,
        "ManualScriptCameraAlgo_ResetForRider",
    ),
    (
        0x0016_9540,
        a_manual_script_camera_algo_reset,
        "ManualScriptCameraAlgo_Reset",
    ),
    (
        0x0016_9570,
        a_manual_script_camera_algo_update,
        "ManualScriptCameraAlgo_Update",
    ),
    (
        0x0016_9828,
        a_manual_script_camera_get_view,
        "ManualScriptCameraAlgo_GetView",
    ),
    (
        0x0016_9cf8,
        a_target_script_camera_algo_ctor,
        "TargetScriptCameraAlgo_ctor",
    ),
    (
        0x0016_9d58,
        a_target_script_camera_algo_reset_for_rider,
        "TargetScriptCameraAlgo_ResetForRider",
    ),
    (
        0x0016_9d80,
        a_target_script_camera_algo_reset,
        "TargetScriptCameraAlgo_Reset",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, adopt_stale, fill, put_vec};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::script_engine::ScriptObjCamera;

    /// The script camera's (`cScriptObjCamera`) camera entity, base transform and X rotation,
    /// where the fixtures write them raw.
    const SCRIPT_OBJ_CAMERA_ENTITY: u32 = 0x14;
    const SCRIPT_OBJ_MATRIX: u32 = 0x30;
    const SCRIPT_OBJ_ROT_X: u32 = 0x70;

    const SEEDS: u32 = 120;
    /// The gate word of the fakes (the real bodies run when it is off).
    const GATE: u32 = DATA + 0x4700;
    const MAGIC: u32 = 0x5e32_0001;
    /// Private fixture space for this module (`DATA+0x1740000 .. DATA+0x1780000`).
    const FIX: u32 = DATA + 0x174_0000;
    const CNT_A: u32 = FIX + 0x10;
    const CNT_B: u32 = FIX + 0x14;
    const FAIL_ARRAY_ALLOC: u32 = FIX + 0x18;
    const TABLE: u32 = FIX + 0x20;
    const OBJ: u32 = FIX + 0x1000;
    const VT: u32 = FIX + 0x2000;
    const LIST: u32 = FIX + 0x3000;
    const NODES: u32 = FIX + 0x4000;
    const SCRIPT: u32 = FIX + 0x8000;
    const ENTITY: u32 = FIX + 0x8100;
    const KEY: u32 = FIX + 0x8200;
    const MATRIX: u32 = SCRIPT + SCRIPT_OBJ_MATRIX;
    const CAM: u32 = FIX + 0x9000;
    const OUT: u32 = FIX + 0xa000;
    const NEWMEM: u32 = FIX + 0xb000;
    const RES: u32 = FIX + 0xc000;
    const AUX: u32 = FIX + 0xd000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put_lit(c: &mut Cpu, off: u32, v: u32) {
        put32(c, GAME_GP - off, v);
    }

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
        put_vec(c, a, [rf(r), rf(r), rf(r), rf(r)]);
    }

    fn put_f(c: &mut Cpu, a: u32, bits: u32) {
        c.bus.write32(a, bits);
    }

    fn next(c: &mut Cpu, at: u32) -> u32 {
        let n = c.bus.read32(at);
        c.bus.write32(at, n + 1);
        n
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn answer_f(c: &mut Cpu, bits: u32) {
        c.f[0] = bits;
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0];
                c.bus.write64(RES, v);
            }
        };
    }

    /// Boundary run: a scrambled machine at `entry`, the fakes armed, then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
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

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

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

            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
                for at in [CNT_A, CNT_B, FAIL_ARRAY_ALLOC] {
                    c.bus.write32(at, 0);
                }
            }
        };
    }

    gated_fakes! {
        fake_controller_ctor s01 OVERRIDE_0015CBA0 f_0015cba0__generated |c| answer(c, 0);
        fake_controller_dtor s01 OVERRIDE_0015CC10 f_0015cc10__generated |c| answer(c, 0);
        fake_list_remove s01 OVERRIDE_0015CA50 f_0015ca50__generated |c| {
            let list = c.g[A0][0] as u32;
            let count = c.bus.read32(list + 4);
            c.bus.write32(list + 4, count.wrapping_sub(1));
            answer(c, 0)
        };
        fake_list_insert s01 OVERRIDE_0015C988 f_0015c988__generated |c| answer(c, 0);
        fake_wobble_init s01 OVERRIDE_0015FFF0 f_0015fff0__generated |c| answer(c, 0);
        fake_operator_new s10 OVERRIDE_00317E30 f_00317e30__generated |c| {
            let failed = c.bus.read32(FAIL_ARRAY_ALLOC) != 0;
            answer(c, if failed { 0 } else { NEWMEM })
        };
        fake_mem_alloc s10 OVERRIDE_00317D70 f_00317d70__generated |c| {
            let n = next(c, CNT_A);
            answer(c, NEWMEM + 0x100 + 0x100 * (n & 3))
        };
        fake_delete_array s10 OVERRIDE_00317E98 f_00317e98__generated |c| answer(c, 0);
        fake_script_obj_ctor s07 OVERRIDE_0027D5E8 f_0027d5e8__generated |c| {
            let n = next(c, CNT_B);
            answer(c, NEWMEM + 0x1000 + 0x100 * (n & 3))
        };
        fake_script_obj_register s07 OVERRIDE_00283298 f_00283298__generated |c| answer(c, 0);
        fake_script_obj_unregister s07 OVERRIDE_002832D8 f_002832d8__generated |c| {
            if c.g[A0][0] as u32 == CAM {
                crate::difftest::store32(c, AUX, 0);
            }
            answer(c, 0)
        };
        fake_script_cam_key s07 OVERRIDE_0027C098 f_0027c098__generated |c| answer(c, KEY);
        fake_script_cam_track s07 OVERRIDE_0027C0F0 f_0027c0f0__generated |c| answer(c, 0);
        fake_default_fov s02 OVERRIDE_00167E30 f_00167e30__generated |c| {
            let v = c.bus.read32(TABLE);
            answer_f(c, v)
        };
        fake_script_algo_ctor s02 OVERRIDE_00169418 f_00169418__generated |c| answer(c, 0);
        fake_jitter_pos s01 OVERRIDE_00160028 f_00160028__generated |c| answer(c, 0);
        fake_jitter_roll s01 OVERRIDE_00160130 f_00160130__generated |c| answer(c, 0);
        fake_wobble_offset s01 OVERRIDE_00160228 f_00160228__generated |c| {
            let q = c.bus.read128(TABLE + 0x10);
            let out = c.g[A0][0] as u32;
            c.bus.write128(out, q);
            answer(c, 0)
        };
        fake_wobble_phase s01 OVERRIDE_001603F0 f_001603f0__generated |c| {
            let v = c.bus.read32(TABLE + 0x20);
            answer_f(c, v)
        };
        fake_sincos s10 OVERRIDE_0031BE50 f_0031be50__generated |c| {
            let x = FpuF32(c.f[12]);
            let s = c.g[A0][0] as u32;
            let co = c.g[A1][0] as u32;
            c.bus.write32(s, (x * FpuF32(0x3f00_0000) - FpuF32(0x3e00_0000)).0);
            c.bus.write32(co, (x * FpuF32(0x3f00_0000) + FpuF32(0x3f00_0000)).0);
            answer(c, 0)
        };
        fake_pose s10 OVERRIDE_0031B748 f_0031b748__generated |c| {
            let m = c.g[A1][0] as u32;
            let out = c.g[A0][0] as u32;
            for i in 0..4 {
                let q = c.bus.read128(m + 16 * i);
                c.bus.write128(out + 16 * i, q);
            }
            answer(c, 0)
        };
        fake_atan s10 OVERRIDE_0031C228 f_0031c228__generated |c| {
            let x = FpuF32(c.f[12]);
            answer_f(c, (x * FpuF32(0x3f00_0000) + FpuF32(0x3e80_0000)).0)
        };
    }

    // --- ScriptCamController. ----------------------------------------------------------------

    #[test]
    fn script_camera_slots_live_until_free() {
        ScriptCameras::check_layout();
        let mut c = crate::difftest::fresh();
        arm(&mut c);
        c.note_block(NEWMEM, 8);
        let objects = [NEWMEM + 0x1000, NEWMEM + 0x1100];
        assert!(script_cam_controller_ctor(&mut c, OBJ, AUX, SCRIPT).is_ok());
        assert_eq!(
            c.live_object::<ScriptCameras>(NEWMEM).unwrap().slots,
            objects
        );
        assert_eq!(c.bus.ram_u32(NEWMEM), 0);
        assert_eq!(c.bus.ram_u32(NEWMEM + 4), 0);
        c.free_block(NEWMEM);
        assert!(c.live_object::<ScriptCameras>(NEWMEM).is_none());
        assert_eq!(c.bus.read32(NEWMEM), objects[0]);
        assert_eq!(c.bus.read32(NEWMEM + 4), objects[1]);
        c.note_block(NEWMEM, 8);
        put32(&mut c, NEWMEM, AUX);
        assert_eq!(script_camera(&mut c, OBJ, 0), AUX);
        assert!(c.live_object::<ScriptCameras>(NEWMEM).is_none());
    }

    #[test]
    fn failed_script_camera_allocation_does_not_adopt_zero() {
        let mut c = crate::difftest::fresh();
        arm(&mut c);
        put32(&mut c, FAIL_ARRAY_ALLOC, 1);
        assert!(script_cam_controller_ctor(&mut c, OBJ, AUX, SCRIPT).is_ok());
        assert!(c.live_object::<ScriptCameras>(0).is_none());
        assert_eq!(c.bus.read32(0), NEWMEM + 0x1000);
        assert_eq!(c.bus.read32(4), NEWMEM + 0x1100);
    }

    #[test]
    fn unregister_can_clear_the_camera_before_delete() {
        let mut c = crate::difftest::fresh();
        arm(&mut c);
        put32(&mut c, OBJ + CTRL_SCRIPT_OBJECTS, AUX);
        put32(&mut c, AUX, CAM);
        crate::difftest::adopt_stale::<ScriptCameras>(&mut c, AUX);
        // A virtual delete of the removed camera would call the counting allocation fake.
        put32(&mut c, CAM + 0xc, VT);
        put32(&mut c, VT + 0xc, MEM_ALLOC_NAMED);
        assert!(script_cam_controller_dtor(&mut c, OBJ, 0).is_ok());
        assert_eq!(script_camera(&mut c, OBJ, 0), 0);
        assert_eq!(c.bus.read32(CNT_A), 0);
    }

    /// Two allocated script object slots, an info pointer and a script handle (the controller
    /// constructor loops over both slots).
    #[test]
    fn script_cam_controller_ctor_boundary() {
        store_v0!(typed, a_script_cam_controller_ctor);
        run(typed, 0x0016_8fe8, SEEDS, &|c, r, _| {
            fill(c, r, OBJ, 0x40);
            put_f(c, TABLE, rf(r));
            args(c, &[OBJ, AUX, AUX + 0x100]);
        });
    }

    /// The destructor over both array shapes (allocated and null array), null and non-null
    /// object slots, a synthetic method table with a varied `this` adjustment and flags.
    #[test]
    fn script_cam_controller_dtor_boundary() {
        run(
            a_script_cam_controller_dtor,
            0x0016_90d0,
            SEEDS,
            &|c, r, seed| {
                fill(c, r, OBJ, 0x40);
                fill(c, r, NEWMEM, 0x80);
                let array = if seed % 4 == 0 { 0 } else { AUX };
                put32(c, OBJ + CTRL_SCRIPT_OBJECTS, array);
                if array != 0 {
                    for i in 0..2u32 {
                        let elem = if seed & (1 << i) == 0 {
                            0
                        } else {
                            let e = NEWMEM + 0x40 * i;
                            let vt = VT + 0x40 * i;
                            let delta = (r.next_u32() as i16 as i32 & !3) as u32;
                            c.bus.write16(vt + 8, delta as u16);
                            put32(c, vt + 0xc, fakes::FAKE + 0x10 * i);
                            put32(c, e + 0xc, vt);
                            e
                        };
                        put32(c, array + 4 * i, elem);
                    }
                    crate::difftest::adopt_stale::<ScriptCameras>(c, array);
                }
                let flags = pick(r, &[0, 1, 2, 3, 0x1_0001, 0xffff_ffff]);
                args(c, &[OBJ, flags]);
            },
        );
    }

    /// Inactive controller; active with an empty list; active list with no matching key;
    /// matching first/second node with positive and non-positive resulting counts.
    #[test]
    fn script_cam_controller_stop_script_camera_boundary() {
        store_v0!(typed, a_script_cam_controller_stop_script_camera);
        run(typed, 0x0016_92d8, SEEDS, &|c, r, seed| {
            fill(c, r, OBJ, 0x40);
            put32(c, OBJ + CTRL_LIST, LIST);
            put32(c, OBJ + CTRL_ACTIVE, if seed % 5 == 0 { 0 } else { 1 });
            put32(c, AUX + 0x1c, 0x1234_5678);
            let n = (seed / 5) % 4;
            let match_at = (seed / 5) % 3;
            put32(c, LIST, if n == 0 { 0 } else { NODES });
            put32(c, LIST + 4, pick(r, &[0, 1, 2, 5, 0xffff_ffff]));
            for i in 0..n {
                let node = NODES + 0x40 * i;
                let key = if i == match_at {
                    0x1234_5678
                } else {
                    r.next_u32() | 1
                };
                put32(c, node + NODE_KEY, key);
                put32(c, node + NODE_NEXT, if i + 1 < n { node + 0x40 } else { 0 });
            }
            // Half the seeds: the script camera is a live typed object with wrong bytes behind it.
            if (seed / 60) % 2 == 1 {
                adopt_stale::<ScriptObjCamera>(c, AUX);
            }
            args(c, &[OBJ, AUX]);
        });
    }

    /// A list pointer, algorithm pointer and incoming `a2` (the node ownership argument), with
    /// blend `f12 = 1.0` and untouched `f13`.
    #[test]
    fn script_cam_controller_push_algorithm_boundary() {
        run(
            a_script_cam_controller_push_algorithm,
            0x0016_9340,
            SEEDS,
            &|c, r, _| {
                fill(c, r, OBJ, 0x20);
                put32(c, OBJ + CTRL_LIST, LIST);
                let arg2 = pick(r, &[0, 1, 2, 0xffff_ffff]);
                args(c, &[OBJ, AUX, arg2]);
            },
        );
    }

    // --- ScriptCameraAlgo and constructors. ----------------------------------------------------

    /// The default FOV fake result, the rider camera index chain and the default axis, with a
    /// filled object so every store shows.
    #[test]
    fn script_camera_algo_ctor_boundary() {
        store_v0!(typed, a_script_camera_algo_ctor);
        run(typed, 0x0016_9418, SEEDS, &|c, r, _| {
            fill(c, r, OBJ, 0x40);
            put_f(c, TABLE, rf(r));
            put_lit(c, LIT_DEFAULT_FOV, rf(r));
            let app = AUX;
            let game = AUX + 0x100;
            let cams = AUX + 0x200;
            let first = AUX + 0x300;
            put32(c, SSX_APP, app);
            put32(c, app + APP_GAME, game);
            put32(c, game + GAME_CAMERAS, cams);
            put32(c, cams + 4, first);
            put32(c, first + 0xac, r.next_u32());
            rq(c, r, DEFAULT_AXIS);
            args(c, &[OBJ]);
            // Half the seeds: the view manager is a live typed object with wrong bytes behind
            // it.
            if r.next_u32() % 2 == 1 {
                crate::difftest::adopt_stale::<ssx3_game_base::view_man::GameViewMan>(c, cams);
            }
        });
    }

    /// The base algorithm constructor fake, wobble init fake, default axis quad and the object
    /// fill (manual algorithm tag/zero angles order).
    #[test]
    fn manual_script_camera_algo_ctor_boundary() {
        store_v0!(typed, a_manual_script_camera_algo_ctor);
        run(typed, 0x0016_94b8, SEEDS, &|c, r, _| {
            fill(c, r, OBJ, 0x40);
            rq(c, r, DEFAULT_AXIS);
            args(c, &[OBJ]);
        });
    }

    /// The target algorithm constructor with the same fakes and axis quad (target tag/zero
    /// angles order).
    #[test]
    fn target_script_camera_algo_ctor_boundary() {
        store_v0!(typed, a_target_script_camera_algo_ctor);
        run(typed, 0x0016_9cf8, SEEDS, &|c, r, _| {
            fill(c, r, OBJ, 0x40);
            rq(c, r, DEFAULT_AXIS);
            args(c, &[OBJ]);
        });
    }

    /// A synthetic `v05` method table slot and a varied signed `this` delta.
    #[test]
    fn manual_script_camera_algo_reset_for_rider_boundary() {
        run(
            a_manual_script_camera_algo_reset_for_rider,
            0x0016_9518,
            SEEDS,
            &|c, r, _| {
                fill(c, r, OBJ, 0x20);
                fill(c, r, VT, 0x20);
                let delta = (r.next_u32() as i16 as i32 & !3) as u32;
                c.bus.write16(VT + 0x28, delta as u16);
                put32(c, VT + 0x2c, fakes::FAKE + 0x10);
                put32(c, OBJ + ALGO_VTABLE, VT);
                args(c, &[OBJ]);
            },
        );
    }

    /// The target `ResetForRider` over the same synthetic `v05` table.
    #[test]
    fn target_script_camera_algo_reset_for_rider_boundary() {
        run(
            a_target_script_camera_algo_reset_for_rider,
            0x0016_9d58,
            SEEDS,
            &|c, r, _| {
                fill(c, r, OBJ, 0x20);
                fill(c, r, VT, 0x20);
                let delta = (r.next_u32() as i16 as i32 & !3) as u32;
                c.bus.write16(VT + 0x28, delta as u16);
                put32(c, VT + 0x2c, fakes::FAKE + 0x10);
                put32(c, OBJ + ALGO_VTABLE, VT);
                args(c, &[OBJ]);
            },
        );
    }

    /// A synthetic `v03` method table slot (`a1 = 0`) and a varied signed `this` delta.
    #[test]
    fn manual_script_camera_algo_reset_boundary() {
        run(
            a_manual_script_camera_algo_reset,
            0x0016_9540,
            SEEDS,
            &|c, r, _| {
                fill(c, r, OBJ, 0x20);
                fill(c, r, VT, 0x20);
                let delta = (r.next_u32() as i16 as i32 & !3) as u32;
                c.bus.write16(VT + 0x18, delta as u16);
                put32(c, VT + 0x1c, fakes::FAKE + 0x20);
                put32(c, OBJ + ALGO_VTABLE, VT);
                args(c, &[OBJ]);
            },
        );
    }

    /// The target `Reset` over the same synthetic `v03` table.
    #[test]
    fn target_script_camera_algo_reset_boundary() {
        run(
            a_target_script_camera_algo_reset,
            0x0016_9d80,
            SEEDS,
            &|c, r, _| {
                fill(c, r, OBJ, 0x20);
                fill(c, r, VT, 0x20);
                let delta = (r.next_u32() as i16 as i32 & !3) as u32;
                c.bus.write16(VT + 0x18, delta as u16);
                put32(c, VT + 0x1c, fakes::FAKE + 0x20);
                put32(c, OBJ + ALGO_VTABLE, VT);
                args(c, &[OBJ]);
            },
        );
    }

    // --- The manual update and view. -----------------------------------------------------------

    /// All atan2 branches: `x != 0` with `x > 0` and `x < 0` (positive and non-positive `y`),
    /// `x == 0` with `y == 0`, `y < 0` and `y > 0`; the second atan2's `h == 0` branches with
    /// `dz == 0`, `dz > 0` and `dz < 0`; its `h < 0` adjustment arms are unreachable because
    /// `h = sqrt(x^2 + y^2) >= 0`.
    #[test]
    fn manual_script_camera_algo_update_boundary() {
        run(
            a_manual_script_camera_algo_update,
            0x0016_9570,
            SEEDS * 2,
            &|c, r, seed| {
                fill(c, r, OBJ, 0x80);
                fill(c, r, SCRIPT, 0x40);
                fill(c, r, KEY, 2);
                fill(c, r, CAM, 0x10);
                put32(c, OBJ + ALGO_SCRIPT_OBJ, SCRIPT);
                put32(c, SCRIPT + SCRIPT_OBJ_CAMERA_ENTITY, ENTITY);
                put32(c, ENTITY + CAMERA_ENTITY_CAMERA, CAM);
                // identity matrix at SCRIPT+0x30 on the branch seeds (general random on the
                // rest), so the difference vector is directly controllable.
                let branch = (seed / 4) % 10;
                let controlled = seed % 4 != 3;
                let mut target_in = [rf(r), rf(r), rf(r)];
                let mut pos_in = [rf(r), rf(r), rf(r)];
                if controlled {
                    for i in 0..4 {
                        put_vec(
                            c,
                            MATRIX + 0x10 * i,
                            match i {
                                0 => [0x3f80_0000, 0, 0, 0],
                                1 => [0, 0x3f80_0000, 0, 0],
                                2 => [0, 0, 0x3f80_0000, 0],
                                _ => [0, 0, 0, 0x3f80_0000],
                            },
                        );
                    }
                    let f = |x: f32| x.to_bits();
                    let (d, t) = match branch {
                        0 => ([f(2.0), f(1.0), f(0.5)], [f(0.0), f(0.0), f(0.0)]),
                        1 => ([f(-3.0), f(2.0), f(1.0)], [f(0.0), f(0.0), f(0.0)]),
                        2 => ([f(-3.0), f(-2.0), f(-1.0)], [f(0.0), f(0.0), f(0.0)]),
                        3 => ([f(0.0), f(0.0), f(0.0)], [f(0.0), f(0.0), f(0.0)]),
                        4 => ([f(0.0), f(0.0), f(2.0)], [f(0.0), f(0.0), f(0.0)]),
                        5 => ([f(0.0), f(0.0), f(-2.0)], [f(0.0), f(0.0), f(0.0)]),
                        6 => ([f(0.0), f(-1.0), f(0.5)], [f(0.0), f(0.0), f(0.0)]),
                        7 => ([f(0.0), f(1.0), f(-0.5)], [f(0.0), f(0.0), f(0.0)]),
                        8 => ([f(-2.0), f(0.0), f(0.0)], [f(0.0), f(0.0), f(0.0)]),
                        _ => ([f(2.0), f(0.0), f(1.5)], [f(0.0), f(0.0), f(0.0)]),
                    };
                    pos_in = d;
                    target_in = t;
                } else {
                    rq(c, r, MATRIX);
                    rq(c, r, MATRIX + 0x10);
                    rq(c, r, MATRIX + 0x20);
                    rq(c, r, MATRIX + 0x30);
                }
                put_f(c, OBJ + ALGO_OX, target_in[0]);
                put_f(c, OBJ + ALGO_OX + 4, target_in[1]);
                put_f(c, OBJ + ALGO_OX + 8, target_in[2]);
                put_f(c, OBJ + ALGO_IN_X, pos_in[0]);
                put_f(c, OBJ + ALGO_IN_X + 4, pos_in[1]);
                put_f(c, OBJ + ALGO_IN_X + 8, pos_in[2]);
                put_f(c, OBJ + ALGO_IN_PITCH, rf(r));
                put_f(c, OBJ + ALGO_IN_ROLL, rf(r));
                put_f(c, OBJ + ALGO_JITTER_POS, rf(r));
                put_f(c, OBJ + ALGO_JITTER_ROLL, rf(r));
                put_f(c, SCRIPT + SCRIPT_OBJ_ROT_X, rf(r));
                put_f(c, KEY, rf(r));
                put_f(c, KEY + 4, rf(r));
                // Half the seeds: the script camera is a live typed object with wrong bytes
                // behind it.
                if (seed / 40) % 2 == 1 {
                    adopt_stale::<ScriptObjCamera>(c, SCRIPT);
                }
                for (off, bits) in [
                    (LIT_DEG_TO_RAD, 0x3c8e_fa35),
                    (LIT_ATAN_A, 0x3fc9_0fdb),
                    (LIT_ATAN_B, 0xbfc9_0fdb),
                    (LIT_ATAN_C, 0x4049_0fdb),
                    (LIT_ATAN_D, 0xc049_0fdb),
                    (LIT_ATAN_E, 0x3fa0_0000),
                    (LIT_ATAN_F, 0xbfa0_0000),
                    (LIT_ATAN_G, 0x4000_0000),
                    (LIT_ATAN_H, 0xc000_0000),
                ] {
                    put_lit(c, off, bits);
                }
                args(c, &[OBJ]);
            },
        );
    }

    /// The view path: identity matrix, camera position and angles, wobble offset vector, phase
    /// and sin/cos results, three axis rotations and the pose output; the fake pose copies the
    /// matrix to `out` so the whole transform is compared in RAM.
    #[test]
    fn manual_script_camera_get_view_boundary() {
        store_v0!(typed, a_manual_script_camera_get_view);
        run(typed, 0x0016_9828, SEEDS, &|c, r, _| {
            put_vec(c, IDENTITY_MAT, [0x3f80_0000, 0, 0, 0]);
            put_vec(c, IDENTITY_MAT + 0x10, [0, 0x3f80_0000, 0, 0]);
            put_vec(c, IDENTITY_MAT + 0x20, [0, 0, 0x3f80_0000, 0]);
            put_vec(c, IDENTITY_MAT + 0x30, [0, 0, 0, 0x3f80_0000]);
            put_vec(c, AXIS_X, [0x3f80_0000, 0, 0, 0]);
            put_vec(c, AXIS_Z, [0, 0, 0x3f80_0000, 0]);
            put_vec(c, AXIS_Y, [0, 0x3f80_0000, 0, 0]);
            fill(c, r, CAM, 0x40);
            put_vec(c, CAM + CAMERA_POSITION, [rf(r), rf(r), rf(r), rf(r)]);
            put_f(c, CAM + CAMERA_ANGLE_X, rf(r));
            put_f(c, CAM + CAMERA_ANGLE_Y, rf(r));
            put_f(c, CAM + CAMERA_ANGLE_Z, rf(r));
            rq(c, r, TABLE + 0x10);
            put_f(c, TABLE + 0x20, rf(r));
            fill(c, r, OUT, 0x10);
            args(c, &[OUT, CAM]);
        });
    }
}
