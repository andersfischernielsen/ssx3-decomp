//! `src/camera/script/scriptcontroller.cpp`, native (cluster n32, list
//! `list-n32-camera-scriptcontroller-4`): `ScriptCamController_StartScriptCamera`
//! (0x169190), `AlgorithmicScriptCameraAlgo_Update` (0x16b180),
//! `CameraTriggerList_ctor` (0x16bee8) and `SubjectScriptCameraAlgo_Update`
//! (0x16a510).
//!
//! The script camera (`sScrCam`, 0x90 bytes), the script controller, the
//! entity cameras and the algorithm lists stay in guest RAM where the
//! register-level code still reads them, through named offsets (`SC_*`,
//! `HDR_*`, `RIDER_*`, etc.). The script camera object (`cScriptObjCamera`)
//! is typed
//! ([`ScriptObjCamera`](ssx3_game_base::script_engine::ScriptObjCamera): its
//! camera entity, algorithm, base transform and rotations), and so is the
//! script entity the entity camera plays
//! ([`ScriptPlayerEntity`](ssx3_game_base::inseq_state::ScriptPlayerEntity):
//! its owner, the script player the subject-rider lookup gets). Calls into code
//! that is still register-level (the camera header/track reads, the
//! subject-rider lookup, the rider's virtual quad getter, `Math_SinCos`,
//! `Math_Atan`, the two wobble updates and the allocation / constructor chain)
//! stay `gcall` / `gvcall`s by address, so the call logs match the old bodies'.
//! Scratch a legacy callee fills (the two sine / cosine pair words
//! `Math_SinCos` writes) lives in a 0x130-byte frame below `sp` at the old
//! offsets.
//!
//! Floats: FPU arithmetic goes through [`FpuF32`] in the old operation order;
//! the VU0 macro code (vector add / subtract / scale by a register, the
//! matrix-vector product, the four-lane dot product and its `sqrt`/`rsqrt`)
//! through [`VuF32`] lane by lane in the old instruction order. `f12` is
//! written where the old bodies wrote it, including the leftover value the
//! algorithmic update's virtual call sees before its sine/cosine calls, and
//! left alone elsewhere; `f13` is never written.
//!
//! Not reproduced on purpose: cycle charges, event delivery, stack frames
//! (the sine/cosine words are lent guest memory, `scratch::lend`), VU0 register / accumulator / FPU register
//! leftovers, FCC leftovers and the stale argument registers the old bodies
//! leave for callees that do not read them. Kernel services: none.

use crate::abi::{arg, set_ret};
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::{FpuF32, VuF32, lanes};
use crate::scriptcontroller::sin_cos;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::anim_model::read_model;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::inseq_state::read_script_player_entity;
use ssx3_game_base::race::{Ai, GameModule, read_rider};
use ssx3_game_base::script_engine::{read_script_obj_camera, with_script_obj_camera};

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

// --- Guest functions still called by address. --------------------------------------------------

/// `InSeq_ChannelGetId(holder)` (the script camera's channel id).
const IN_SEQ_CHANNEL_GET_ID: u32 = 0x0027_43c8;
/// The four script camera algorithm constructors.
const MANUAL_SCRIPT_CAMERA_ALGO_CTOR: u32 = 0x0016_94b8;
const TARGET_SCRIPT_CAMERA_ALGO_CTOR: u32 = 0x0016_9cf8;
const SUBJECT_SCRIPT_CAMERA_ALGO_CTOR: u32 = 0x0016_a458;
const ALGORITHMIC_SCRIPT_CAMERA_ALGO_CTOR: u32 = 0x0016_ad38;

/// `ScriptCam_AlgorithmicGetHeader(cam)` / `ScriptCam_SubjectGetHeader(cam)` (the header with the
/// near/far floats, blend, max step and subject/world-relative bytes).
const CAMERA_HEADER_ALGORITHMIC: u32 = 0x0027_c6a0;
const CAMERA_HEADER_SUBJECT: u32 = 0x0027_c4b8;
/// `ScriptCam_ReadAlgorithmicFields(cam, &self->ox)` (nine floats) and
/// `ScriptCam_ReadSubjectFields(cam, &self->ox)` (the same nine floats).
const CAMERA_TRACKS: u32 = 0x0027_c6f8;
const CAMERA_SUBJECT_FRAME: u32 = 0x0027_c510;
/// `cSSXScriptEngine_GetSubjectRider(engine, subject, context)`.
const SCRIPT_ENGINE_RIDER: u32 = 0x0027_9f18;
/// `Math_Atan(x in f12)` (result in `f0`).
const MATH_ATAN: u32 = 0x0031_c228;

// --- Guest data. -------------------------------------------------------------------------------

/// The value of `gp` the game runs with (globals are addressed relative to it).
const GP_BASE: u32 = 0x004a_30f0;
/// `gp - 0x84c` (the script engine) and `gp - 0x848` (the `SSXApp` chain to the first rider).
const GP_SCRIPT_ENGINE: u32 = 0x84c;
const GP_SSX_APP: u32 = 0x848;
const APP_GAME: u32 = 0x84;
#[cfg(test)]
const GAME_RACE: u32 = 0x0c;
#[cfg(test)]
const RACE_RIDERS: u32 = 0x28;

/// The script camera controller's (`ScriptCamController`) active flag, and the entity camera's
/// (raw) script entity.
const CTRL_ACTIVE: u32 = 0x18;
const CAMERA_CHANNEL_ID: u32 = 0x8;

/// The script camera object (`sScrCam`) fields.
const SC_ROLL: u32 = 0x0;
const SC_X4: u32 = 0x4;
const SC_X8: u32 = 0x8;
const SC_SCRIPT_OBJ: u32 = 0x14;
const SC_POS: u32 = 0x20;
const SC_TARGET: u32 = 0x30;
const SC_TARGET_W: u32 = 0x3c;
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
const SC_JITTERER: u32 = 0x70;

/// The entity camera's (raw, `script->camera_entity`) script entity (`mpEntity`, a typed
/// `cScriptPlayerEntity`: its `mpOwner` is read through the view).
const HOLDER_CAMERA: u32 = 0x8;

/// The camera header fields.
const HDR_NEAR: u32 = 0x0;
const HDR_FAR: u32 = 0x4;
const HDR_BLEND: u32 = 0x14;
const HDR_MAX_STEP: u32 = 0x18;
const HDR_SUBJECT_ALGORITHMIC: u32 = 0x1d;
const HDR_WORLD_RELATIVE: u32 = 0x1e;
const HDR_SUBJECT_SUBJECT: u32 = 0x22;

/// The subject rider fields.
const RIDER_CAMERA_OBJ: u32 = 0x6c0;

/// `.lit4` offsets (`gp - off`) used by the algorithmic update: degree/radian factors, the two
/// atan2 constant sets, the length and step factors.
const GP_DEG_TO_RAD: u32 = 0x64d0;
const GP_PITCH_DEG: u32 = 0x64bc;
const GP_YAW_NEG_HALF_PI: u32 = 0x64cc;
const GP_YAW_POS_HALF_PI: u32 = 0x64c8;
const GP_YAW_PI_ADD: u32 = 0x64c4;
const GP_YAW_PI_SUB: u32 = 0x64c0;
const GP_PITCH_NEG_HALF_PI: u32 = 0x64b8;
const GP_PITCH_POS_HALF_PI: u32 = 0x64b4;
const GP_PITCH_PI_ADD: u32 = 0x64b0;
const GP_PITCH_PI_SUB: u32 = 0x64ac;
const GP_LENGTH_FACTOR: u32 = 0x64a8;
const GP_STEP_FACTOR: u32 = 0x64a4;
const GP_T2_YAW_NEG_HALF_PI: u32 = 0x64a0;
const GP_T2_YAW_POS_HALF_PI: u32 = 0x649c;
const GP_T2_YAW_PI_ADD: u32 = 0x6498;
const GP_T2_YAW_PI_SUB: u32 = 0x6494;
const GP_X48_NEG_HALF_PI: u32 = 0x6490;
const GP_X48_POS_HALF_PI: u32 = 0x648c;
const GP_X48_PI_ADD: u32 = 0x6488;
const GP_X48_PI_SUB: u32 = 0x6484;

/// `.lit4` offsets used by the subject update: its own degree/radian factor and two atan2
/// constant sets.
const GP_SUBJECT_DEG: u32 = 0x651c;
const GP_SUBJECT_YAW_NEG_HALF_PI: u32 = 0x6518;
const GP_SUBJECT_YAW_POS_HALF_PI: u32 = 0x6514;
const GP_SUBJECT_YAW_PI_ADD: u32 = 0x6510;
const GP_SUBJECT_YAW_PI_SUB: u32 = 0x650c;
const GP_SUBJECT_X48_NEG_HALF_PI: u32 = 0x6508;
const GP_SUBJECT_X48_POS_HALF_PI: u32 = 0x6504;
const GP_SUBJECT_X48_PI_ADD: u32 = 0x6500;
const GP_SUBJECT_X48_PI_SUB: u32 = 0x64fc;

/// Allocation tags (`0x460000 - back`) and the flags of the script camera blocks.
const SCRIPT_CAMERA_TAG_MANUAL: u32 = 0x0045_beb0;
const SCRIPT_CAMERA_TAG_TARGET: u32 = 0x0045_bed0;
const SCRIPT_CAMERA_TAG_SUBJECT: u32 = 0x0045_bef0;
const SCRIPT_CAMERA_TAG_ALGORITHMIC: u32 = 0x0045_bf10;
const ALLOC_FLAGS: u32 = 0x2000_0000;
const SCRIPT_CAMERA_ALGO_SIZE_MANUAL: u32 = 0xb0;
const SCRIPT_CAMERA_ALGO_SIZE_TARGET: u32 = 0xb0;
const SCRIPT_CAMERA_ALGO_SIZE_SUBJECT: u32 = 0xa0;
const SCRIPT_CAMERA_ALGO_SIZE_ALGORITHMIC: u32 = 0xa0;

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

/// A VU result as an FPU value (the bits move through `cfc2` / `mtc1`) and back.
fn vu(f: FpuF32) -> VuF32 {
    VuF32(f.0)
}

/// A typed rider quad as the register-level lane type.
fn quad(v: [f32; 4]) -> V4 {
    v.map(VuF32::from_f32)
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

fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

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

/// The four-lane dot product the old bodies build in `vf4.x`: `vmul`, then `adda.x` (lane x plus
/// lane y), `madda.x` and `madd.x` with `vf6.x = 1` (plus lane z, plus lane w).
fn vdot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// The non-zero `x` path of the inlined `atan2(y, x)` around `Math_Atan` (0x31c228): divide, call,
/// then on a negative `x` add `pi` when `y > 0` or subtract it otherwise. Leaves `f12` at the
/// result, as the old body's `mov.s f12, f0` and corrections do.
fn atan_call(c: &mut Cpu, y: FpuF32, x: FpuF32, pi_add_off: u32, pi_sub_off: u32) -> R<FpuF32> {
    c.f[12] = y.div(x).0;
    gcall(c, MATH_ATAN, NO_ARGS)?;
    let mut r = FpuF32(c.f[0]);
    if x.lt(FpuF32::ZERO) {
        if FpuF32::ZERO.lt(y) {
            r = r + lit(c, pi_add_off);
        } else {
            r = r - lit(c, pi_sub_off);
        }
    }
    c.f[12] = r.0;
    Ok(r)
}

/// One script camera algorithm allocation: `EA_MemAllocNamed(size, tag, 0x20000000, 0)` then its
/// constructor.
fn script_camera_new(c: &mut Cpu, size: u32, tag: u32, ctor: u32) -> R<u32> {
    let mem = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, size, tag, ALLOC_FLAGS, 0)?;
    gcall(c, ctor, [mem])
}

// --- ScriptCamController_StartScriptCamera (0x169190). ----------------------------------------

/// `void ScriptCamController_StartScriptCamera(ScriptCamController* this, ScriptCam* cam)`
/// (0x169190): read the script camera's kind through its channel id (0 manual, 1 target,
/// 2 subject, 3 algorithmic), allocate and construct that algorithm, hand it the camera
/// (`SetScriptObj`), store it as the camera's algorithm (`mpCameraAlgorithm`), push it on the
/// controller with arg 1 and mark the controller active (`this + 0x18 = 1`). Other kinds do
/// nothing.
pub fn script_cam_controller_start_script_camera(c: &mut Cpu, this: u32, cam: u32) -> R<()> {
    let holder = read_script_obj_camera(c, cam, |o| o.camera_entity);
    let channel = rd32(c, holder.wrapping_add(CAMERA_CHANNEL_ID));
    let _ = gcall(c, IN_SEQ_CHANNEL_GET_ID, [channel])?;
    let v1 = c.g[V0][0];
    let kind = if v1 == 1 {
        Some(1u32)
    } else if (v1 as i64) < 2 {
        if v1 == 0 { Some(0u32) } else { None }
    } else if v1 == 2 {
        Some(2u32)
    } else if v1 == 3 {
        Some(3u32)
    } else {
        None
    };
    let algo = match kind {
        Some(0) => script_camera_new(
            c,
            SCRIPT_CAMERA_ALGO_SIZE_MANUAL,
            SCRIPT_CAMERA_TAG_MANUAL,
            MANUAL_SCRIPT_CAMERA_ALGO_CTOR,
        )?,
        Some(1) => script_camera_new(
            c,
            SCRIPT_CAMERA_ALGO_SIZE_TARGET,
            SCRIPT_CAMERA_TAG_TARGET,
            TARGET_SCRIPT_CAMERA_ALGO_CTOR,
        )?,
        Some(2) => script_camera_new(
            c,
            SCRIPT_CAMERA_ALGO_SIZE_SUBJECT,
            SCRIPT_CAMERA_TAG_SUBJECT,
            SUBJECT_SCRIPT_CAMERA_ALGO_CTOR,
        )?,
        Some(3) => script_camera_new(
            c,
            SCRIPT_CAMERA_ALGO_SIZE_ALGORITHMIC,
            SCRIPT_CAMERA_TAG_ALGORITHMIC,
            ALGORITHMIC_SCRIPT_CAMERA_ALGO_CTOR,
        )?,
        _ => return Ok(()),
    };
    crate::camera_fields::call_set_script_object(c, algo, cam)?;
    with_script_obj_camera(c, cam, |o| o.algorithm = algo);
    crate::scriptcontroller::call_script_cam_controller_push_algorithm(c, this, algo, 1)?;
    wr32(c, this.wrapping_add(CTRL_ACTIVE), 1);
    Ok(())
}

// --- AlgorithmicScriptCameraAlgo_Update (0x16b180). --------------------------------------------

/// `void AlgorithmicScriptCameraAlgo_Update(AlgorithmicScriptCameraAlgo* this)` (0x16b180): the
/// script relative camera's per-frame update. Reads the header and the nine track fields, writes
/// near/far, roll and pitch, resolves the subject rider (or the first AI rider), derives the
/// look direction from the header's world-relative flag (two `Math_SinCos` calls), places the
/// position at the rider's camera quad plus the scaled front and up vectors, blends the target
/// toward the offset position with the header max-step clamp, derives yaw and x48 from
/// `pos - target` and updates the two wobble jitterers.
pub fn algorithmic_script_camera_algo_update(c: &mut Cpu, this: u32) -> R<()> {
    let script = rd32(c, this.wrapping_add(SC_SCRIPT_OBJ));
    let holder = read_script_obj_camera(c, script, |o| o.camera_entity);
    let cam = rd32(c, holder.wrapping_add(HOLDER_CAMERA));
    let header = gcall(c, CAMERA_HEADER_ALGORITHMIC, [cam])?;
    let engine = rd32(c, GP_BASE.wrapping_sub(GP_SCRIPT_ENGINE));
    let subject = c.lb(header.wrapping_add(HDR_SUBJECT_ALGORITHMIC)) as u32;
    let context = read_script_player_entity(c, cam, |e| e.owner);
    let _ = gcall(c, SCRIPT_ENGINE_RIDER, [engine, subject, context])?;
    let near = rdf(c, header.wrapping_add(HDR_NEAR));
    let rider_wide = c.g[V0][0];
    let rider = if rider_wide != 0 {
        rider_wide as u32
    } else {
        let app = rd32(c, GP_BASE.wrapping_sub(GP_SSX_APP));
        let game = rd32(c, app.wrapping_add(APP_GAME));
        let race = c.read_object::<GameModule, _>(game, |g| g.ai);
        c.read_object::<Ai, _>(race, |a| a.riders[0])
    };

    wrf(c, this.wrapping_add(SC_X4), near);
    let far = rdf(c, header.wrapping_add(HDR_FAR));
    wrf(c, this.wrapping_add(SC_X8), far);

    gcall(c, CAMERA_TRACKS, [cam, this.wrapping_add(SC_OX)])?;
    let deg = lit(c, GP_DEG_TO_RAD);
    c.f[12] = deg.0;
    let r64 = rdf(c, this.wrapping_add(SC_R64));
    let r60 = rdf(c, this.wrapping_add(SC_R60));
    let roll = r64 * deg;
    let script = rd32(c, this.wrapping_add(SC_SCRIPT_OBJ));
    let r60_rad = r60 * deg;
    wrf(c, this.wrapping_add(SC_ROLL), roll);
    let rot_x = FpuF32::from_f32(read_script_obj_camera(c, script, |o| o.base_rot_x));
    let pitch = r60_rad + rot_x;
    wrf(c, this.wrapping_add(SC_PITCH), pitch);

    let world_relative = c.lb(header.wrapping_add(HDR_WORLD_RELATIVE));
    let (yaw, pitch, k) = if world_relative != 0 {
        let dist = rdf(c, this.wrapping_add(SC_DIST));
        let r5c = rdf(c, this.wrapping_add(SC_R5C));
        let yaw = dist * deg;
        let k = rdf(c, this.wrapping_add(SC_OZ));
        let pitch = r5c * deg;
        (yaw, pitch, k)
    } else {
        let front = quad(read_rider(c, rider, |x| x.matrix[1]));
        let vx = FpuF32(front[0].0);
        let vy = FpuF32(front[1].0);
        let vz = FpuF32(front[2].0);
        let dist = rdf(c, this.wrapping_add(SC_DIST));
        let a = dist * deg;
        let len = {
            let xx = vx * vx;
            let yy = vy * vy;
            (xx + yy).sqrt()
        };
        let yaw = if len.eq_s(FpuF32::ZERO) {
            if vz.eq_s(FpuF32::ZERO) {
                vz - a
            } else if FpuF32::ZERO.le(vz) {
                lit(c, GP_YAW_POS_HALF_PI) - a
            } else {
                lit(c, GP_YAW_NEG_HALF_PI) - a
            }
        } else {
            let r = atan_call(c, vz, len, GP_YAW_PI_ADD, GP_YAW_PI_SUB)?;
            r - a
        };
        let r5c = rdf(c, this.wrapping_add(SC_R5C));
        let b = r5c * lit(c, GP_PITCH_DEG);
        let pitch = if vx.eq_s(FpuF32::ZERO) {
            if vy.eq_s(FpuF32::ZERO) {
                b + vy
            } else if FpuF32::ZERO.le(vy) {
                b + lit(c, GP_PITCH_POS_HALF_PI)
            } else {
                b + lit(c, GP_PITCH_NEG_HALF_PI)
            }
        } else {
            let r = atan_call(c, vy, vx, GP_PITCH_PI_ADD, GP_PITCH_PI_SUB)?;
            b + r
        };
        let k = rdf(c, this.wrapping_add(SC_OZ));
        (yaw, pitch, k)
    };

    let script = rd32(c, this.wrapping_add(SC_SCRIPT_OBJ));
    let model = read_rider(c, rider, |x| x.anim_model);
    let scale = quad(read_model(c, model, |m| m.scale));
    let (rot_y, rot_z) = read_script_obj_camera(c, script, |o| {
        (
            FpuF32::from_f32(o.base_rot_y),
            FpuF32::from_f32(o.base_rot_z),
        )
    });
    let pit = pitch + rot_z;
    let yaw = yaw + rot_y;
    let rp = gvcall(c, rider.wrapping_add(RIDER_CAMERA_OBJ), 0, 5, &NO_ARGS)?;

    let front = quad(read_rider(c, rider, |x| x.matrix[1]));
    let scalar_front = rdf(c, this.wrapping_add(SC_OX)) * FpuF32(scale[1].0);
    let front_scaled = vscale(front, vu(scalar_front));
    let rp_quad = c.peek_at(&[rp], |c| rdq(c, rp));
    let sum = vadd(rp_quad, front_scaled);
    let up = quad(read_rider(c, rider, |x| x.matrix[2]));
    let scalar_up = rdf(c, this.wrapping_add(SC_OY)) * FpuF32(scale[0].0);
    let up_scaled = vscale(up, vu(scalar_up));
    let target_total = vadd(sum, up_scaled);
    wrq(c, this.wrapping_add(SC_POS), target_total);

    c.f[12] = pit.0;
    let (s0, c0) = sin_cos(c)?;
    c.f[12] = yaw.0;
    let (s1, c1) = sin_cos(c)?;
    let dx = c1 * c0;
    let dy = c1 * s0;
    let dz = -s1;
    let d = [vu(dx), vu(dy), vu(dz), VuF32::ZERO];
    let scaled_d = vscale(d, vu(k));
    let pos = rdq(c, this.wrapping_add(SC_POS));
    let t = vsub(pos, scaled_d);
    let blend = rdf(c, header.wrapping_add(HDR_BLEND));
    let term1 = vscale(t, vu(blend));
    let blend2 = rdf(c, header.wrapping_add(HDR_BLEND));
    let one_minus = FpuF32::ONE - blend2;
    let target_old = rdq(c, this.wrapping_add(SC_TARGET));
    let term2 = vscale(target_old, vu(one_minus));
    let nt_raw = vadd(term1, term2);
    let nt = [nt_raw[0], nt_raw[1], nt_raw[2], VuF32::ONE];
    let dv = vsub(nt, target_old);
    let length_factor = lit(c, GP_LENGTH_FACTOR);
    let len_f = FpuF32(VuF32::sqrt(vdot(dv, dv)).0);
    let len_scaled = len_f * length_factor;
    let max_step = rdf(c, header.wrapping_add(HDR_MAX_STEP));
    if max_step.lt(len_scaled) {
        let inv = VuF32::rsqrt(VuF32::ONE, vdot(dv, dv));
        let norm = vscale(dv, inv);
        let step = max_step * lit(c, GP_STEP_FACTOR);
        let delta = vscale(norm, vu(step));
        let target_now = rdq(c, this.wrapping_add(SC_TARGET));
        wrq(c, this.wrapping_add(SC_TARGET), vadd(target_now, delta));
        wrf(c, this.wrapping_add(SC_TARGET_W), FpuF32::ONE);
    } else {
        wrq(c, this.wrapping_add(SC_TARGET), nt);
    }

    let pos_now = rdq(c, this.wrapping_add(SC_POS));
    let target_now = rdq(c, this.wrapping_add(SC_TARGET));
    let t2 = vsub(pos_now, target_now);
    let tx = FpuF32(t2[0].0);
    let ty = FpuF32(t2[1].0);
    let tz = FpuF32(t2[2].0);
    let zero = FpuF32::ZERO;
    let yaw_t2 = if tx.eq_s(zero) {
        if ty.eq_s(zero) {
            c.f[12] = ty.0;
            ty
        } else if zero.le(ty) {
            let r = lit(c, GP_T2_YAW_POS_HALF_PI);
            c.f[12] = r.0;
            r
        } else {
            let r = lit(c, GP_T2_YAW_NEG_HALF_PI);
            c.f[12] = r.0;
            r
        }
    } else {
        atan_call(c, ty, tx, GP_T2_YAW_PI_ADD, GP_T2_YAW_PI_SUB)?
    };
    let xx = tx * tx;
    wrf(c, this.wrapping_add(SC_YAW), yaw_t2);
    let yy = ty * ty;
    let h = (xx + yy).sqrt();
    let x48 = if h.eq_s(zero) {
        if tz.eq_s(zero) {
            tz
        } else if zero.le(tz) {
            lit(c, GP_X48_POS_HALF_PI)
        } else {
            lit(c, GP_X48_NEG_HALF_PI)
        }
    } else {
        atan_call(c, tz, h, GP_X48_PI_ADD, GP_X48_PI_SUB)?
    };
    let focus = rdf(c, this.wrapping_add(SC_R68));
    wrf(c, this.wrapping_add(SC_X48), x48);
    crate::camera::call_camera_wobble_update_target(c, this.wrapping_add(SC_JITTERER), focus.0)?;
    let roll_amount = rdf(c, this.wrapping_add(SC_R6C));
    crate::camera::call_camera_wobble_update_roll(
        c,
        this.wrapping_add(SC_JITTERER),
        roll_amount.0,
    )?;
    Ok(())
}

// --- CameraTriggerList_ctor (0x16bee8). --------------------------------------------------------

/// `CameraTriggerList* CameraTriggerList_ctor(CameraTriggerList* this)` (0x16bee8): clear the
/// list's first word and return `this`.
pub fn camera_trigger_list_ctor(c: &mut Cpu, this: u32) -> u32 {
    wr32(c, this, 0);
    this
}

// --- SubjectScriptCameraAlgo_Update (0x16a510). -----------------------------------------------

/// `void SubjectScriptCameraAlgo_Update(SubjectScriptCameraAlgo* this)` (0x16a510): the script
/// target camera's per-frame update. Reads the subject header and the nine track fields, writes
/// near/far, roll and pitch, transforms `(ox, oy, oz, old target.w)` through the script object's
/// base matrix into the target, resolves the subject rider (or the first AI rider), places the
/// position at the rider's camera quad plus the scaled front and up vectors, derives yaw and x48
/// from `pos - target` and updates the two wobble jitterers.
pub fn subject_script_camera_algo_update(c: &mut Cpu, this: u32) -> R<()> {
    let script = rd32(c, this.wrapping_add(SC_SCRIPT_OBJ));
    let holder = read_script_obj_camera(c, script, |o| o.camera_entity);
    let cam = rd32(c, holder.wrapping_add(HOLDER_CAMERA));
    let header = gcall(c, CAMERA_HEADER_SUBJECT, [cam])?;
    let engine = rd32(c, GP_BASE.wrapping_sub(GP_SCRIPT_ENGINE));
    let subject = c.lb(header.wrapping_add(HDR_SUBJECT_SUBJECT)) as u32;
    let context = read_script_player_entity(c, cam, |e| e.owner);
    // The script camera whose base transform places the target.
    let basis = rd32(c, this.wrapping_add(SC_SCRIPT_OBJ));
    let _ = gcall(c, SCRIPT_ENGINE_RIDER, [engine, subject, context])?;
    let near = rdf(c, header.wrapping_add(HDR_NEAR));
    let rider_wide = c.g[V0][0];
    let rider = if rider_wide != 0 {
        rider_wide as u32
    } else {
        let app = rd32(c, GP_BASE.wrapping_sub(GP_SSX_APP));
        let game = rd32(c, app.wrapping_add(APP_GAME));
        let race = c.read_object::<GameModule, _>(game, |g| g.ai);
        c.read_object::<Ai, _>(race, |a| a.riders[0])
    };
    wrf(c, this.wrapping_add(SC_X4), near);
    let far = rdf(c, header.wrapping_add(HDR_FAR));
    wrf(c, this.wrapping_add(SC_X8), far);
    gcall(c, CAMERA_SUBJECT_FRAME, [cam, this.wrapping_add(SC_OX)])?;

    let model = read_rider(c, rider, |x| x.anim_model);
    let scale = quad(read_model(c, model, |m| m.scale));
    let r64 = rdf(c, this.wrapping_add(SC_R64));
    let deg = lit(c, GP_SUBJECT_DEG);
    let roll = r64 * deg;
    let script = rd32(c, this.wrapping_add(SC_SCRIPT_OBJ));
    let r60 = rdf(c, this.wrapping_add(SC_R60));
    wrf(c, this.wrapping_add(SC_ROLL), roll);
    let r60_rad = r60 * deg;
    let old_w = rdf(c, this.wrapping_add(SC_TARGET_W));
    let rot_x = FpuF32::from_f32(read_script_obj_camera(c, script, |o| o.base_rot_x));
    let ox = rdf(c, this.wrapping_add(SC_OX));
    let oy = rdf(c, this.wrapping_add(SC_OY));
    let pitch = r60_rad + rot_x;
    let oz = rdf(c, this.wrapping_add(SC_OZ));
    wrf(c, this.wrapping_add(SC_PITCH), pitch);
    let target_in = [vu(ox), vu(oy), vu(oz), vu(old_w)];
    wrq(c, this.wrapping_add(SC_TARGET), target_in);
    let mat = read_script_obj_camera(c, basis, |o| o.base_transform).map(lanes);
    let target_t = vecmat(&mat, target_in);
    wrq(c, this.wrapping_add(SC_TARGET), target_t);

    let rp = gvcall(c, rider.wrapping_add(RIDER_CAMERA_OBJ), 0, 5, &NO_ARGS)?;
    let front = quad(read_rider(c, rider, |x| x.matrix[1]));
    let scalar_front = rdf(c, this.wrapping_add(SC_DIST)) * FpuF32(scale[1].0);
    let front_scaled = vscale(front, vu(scalar_front));
    let rp_quad = c.peek_at(&[rp], |c| rdq(c, rp));
    let sum = vadd(rp_quad, front_scaled);
    let r5c = rdf(c, this.wrapping_add(SC_R5C));
    let scalar_up = r5c * FpuF32(scale[0].0);
    let up = quad(read_rider(c, rider, |x| x.matrix[2]));
    let up_scaled = vscale(up, vu(scalar_up));
    let pos = vadd(sum, up_scaled);
    wrq(c, this.wrapping_add(SC_POS), pos);

    let pos_now = rdq(c, this.wrapping_add(SC_POS));
    let target_now = rdq(c, this.wrapping_add(SC_TARGET));
    let t2 = vsub(pos_now, target_now);
    let tx = FpuF32(t2[0].0);
    let ty = FpuF32(t2[1].0);
    let tz = FpuF32(t2[2].0);
    let zero = FpuF32::ZERO;
    let yaw = if tx.eq_s(zero) {
        if ty.eq_s(zero) {
            c.f[12] = ty.0;
            ty
        } else if zero.le(ty) {
            let r = lit(c, GP_SUBJECT_YAW_POS_HALF_PI);
            c.f[12] = r.0;
            r
        } else {
            let r = lit(c, GP_SUBJECT_YAW_NEG_HALF_PI);
            c.f[12] = r.0;
            r
        }
    } else {
        atan_call(c, ty, tx, GP_SUBJECT_YAW_PI_ADD, GP_SUBJECT_YAW_PI_SUB)?
    };
    let xx = tx * tx;
    wrf(c, this.wrapping_add(SC_YAW), yaw);
    let yy = ty * ty;
    let h = (xx + yy).sqrt();
    let x48 = if h.eq_s(zero) {
        if tz.eq_s(zero) {
            tz
        } else if zero.le(tz) {
            lit(c, GP_SUBJECT_X48_POS_HALF_PI)
        } else {
            lit(c, GP_SUBJECT_X48_NEG_HALF_PI)
        }
    } else {
        atan_call(c, tz, h, GP_SUBJECT_X48_PI_ADD, GP_SUBJECT_X48_PI_SUB)?
    };
    let focus = rdf(c, this.wrapping_add(SC_R68));
    wrf(c, this.wrapping_add(SC_X48), x48);
    crate::camera::call_camera_wobble_update_target(c, this.wrapping_add(SC_JITTERER), focus.0)?;
    let roll_amount = rdf(c, this.wrapping_add(SC_R6C));
    crate::camera::call_camera_wobble_update_roll(
        c,
        this.wrapping_add(SC_JITTERER),
        roll_amount.0,
    )?;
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

fn a_script_cam_controller_start_script_camera(c: &mut Cpu) {
    adapt(c, e_script_cam_controller_start_script_camera)
}

fn e_script_cam_controller_start_script_camera(c: &mut Cpu, a: &Args) -> Done {
    script_cam_controller_start_script_camera(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_algorithmic_script_camera_algo_update(c: &mut Cpu) {
    adapt(c, e_algorithmic_script_camera_algo_update)
}

fn e_algorithmic_script_camera_algo_update(c: &mut Cpu, a: &Args) -> Done {
    algorithmic_script_camera_algo_update(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_camera_trigger_list_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r: R<u32> = Ok(camera_trigger_list_ctor(c, arg(c, 0)));
    done(c, ra, r);
}

fn a_subject_script_camera_algo_update(c: &mut Cpu) {
    adapt(c, e_subject_script_camera_algo_update)
}

fn e_subject_script_camera_algo_update(c: &mut Cpu, a: &Args) -> Done {
    subject_script_camera_algo_update(c, a.w(0))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// ScriptCamController_StartScriptCamera called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_script_cam_controller_start_script_camera(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00169190;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_script_cam_controller_start_script_camera)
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
        let r = script_cam_controller_start_script_camera(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0016_9190,
        a_script_cam_controller_start_script_camera,
        "ScriptCamController_StartScriptCamera",
    ),
    (
        0x0016_b180,
        a_algorithmic_script_camera_algo_update,
        "AlgorithmicScriptCameraAlgo_Update",
    ),
    (
        0x0016_bee8,
        a_camera_trigger_list_ctor,
        "CameraTriggerList_ctor",
    ),
    (
        0x0016_a510,
        a_subject_script_camera_algo_update,
        "SubjectScriptCameraAlgo_Update",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, adopt_stale, fill, put_vec};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::inseq_state::ScriptPlayerEntity;
    use ssx3_game_base::script_engine::ScriptObjCamera;

    /// The script entity's `mpOwner`, where the fixtures write it raw.
    const CAMERA_CONTEXT: u32 = 0x8;

    const GATE: u32 = DATA + 0x4730;
    const MAGIC: u32 = 0x5e32_0004;
    const FIX: u32 = DATA + 0x174_0000;

    const RESULT: u32 = FIX + 0x0000;
    const ANS_RIDER64: u32 = FIX + 0x0010;
    const ANS_KIND64: u32 = FIX + 0x0018;

    const SELF: u32 = FIX + 0x0100;
    const SCRIPT: u32 = FIX + 0x0200;
    const HOLDER: u32 = FIX + 0x0300;
    const CAM: u32 = FIX + 0x0340;
    const HEADER: u32 = FIX + 0x0400;
    const TRACK: u32 = FIX + 0x0500;
    const QUAD: u32 = FIX + 0x0600;
    const VT: u32 = FIX + 0x0700;
    const MODEL_A: u32 = FIX + 0x0800;
    const MODEL_B: u32 = FIX + 0x0a00;
    const RIDER_FRONT: u32 = 0x1b0;
    const RIDER_UP: u32 = 0x1c0;
    const RIDER_MODEL: u32 = 0x780;
    /// The model's scale quad (`cAnimModel::ScaleVect`).
    const MODEL_ROT: u32 = 0x140;
    const RIDER_A: u32 = FIX + 0x1000;
    const RIDER_B: u32 = FIX + 0x2000;
    const APP: u32 = FIX + 0x3000;
    const GAME: u32 = FIX + 0x3100;
    const RACE: u32 = FIX + 0x3200;
    const ENGINE: u32 = FIX + 0x3300;

    const THIS: u32 = FIX + 0x100;
    const CAM_SCRIPT: u32 = FIX + 0x200;
    const CAM_HOLDER: u32 = FIX + 0x300;
    const CAM_CHANNEL: u32 = FIX + 0x340;
    const NEWMEM: u32 = FIX + 0x4000;

    const RIG_FN: u32 = 0x0015_f680;

    /// The script camera's (`cScriptObjCamera`) camera entity, base transform and rotations,
    /// where the fixtures write them raw.
    const CAMERA_SCRIPT_HOLDER: u32 = 0x14;
    const SCRIPT_OBJ_HOLDER: u32 = 0x14;
    const SCRIPT_MATRIX: u32 = 0x30;
    const SCRIPT_ROT_X: u32 = 0x70;
    const SCRIPT_ROT_Y: u32 = 0x74;
    const SCRIPT_ROT_Z: u32 = 0x78;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put8(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write8(a, v as u8);
    }

    fn put16(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write16(a, v as u16);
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

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn answer64(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    // --- Gated fake callees (armed per machine through `GATE`). ---------------------------------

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
                $(
                    hook(
                        ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                        $name);
                )*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_inseq s07 OVERRIDE_002743C8 f_002743c8__generated |c| {
            let v = c.bus.read64(ANS_KIND64);
            answer64(c, v)
        };
        fake_alloc s10 OVERRIDE_00317D70 f_00317d70__generated |c| answer(c, NEWMEM);
        fake_manual_ctor s02 OVERRIDE_001694B8 f_001694b8__generated |c| {
            answer(c, c.g[A0][0] as u32)
        };
        fake_target_ctor s02 OVERRIDE_00169CF8 f_00169cf8__generated |c| {
            answer(c, c.g[A0][0] as u32)
        };
        fake_subject_ctor s02 OVERRIDE_0016A458 f_0016a458__generated |c| {
            answer(c, c.g[A0][0] as u32)
        };
        fake_algo_ctor s02 OVERRIDE_0016AD38 f_0016ad38__generated |c| {
            answer(c, c.g[A0][0] as u32)
        };
        fake_set_script_obj s02 OVERRIDE_001694A8 f_001694a8__generated |c| answer(c, 0);
        fake_push s02 OVERRIDE_00169340 f_00169340__generated |c| answer(c, 0);
        fake_header_algo s07 OVERRIDE_0027C6A0 f_0027c6a0__generated |c| answer(c, HEADER);
        fake_header_subject s07 OVERRIDE_0027C4B8 f_0027c4b8__generated |c| answer(c, HEADER);
        fake_tracks s07 OVERRIDE_0027C6F8 f_0027c6f8__generated |c| {
            let dst = c.g[A1][0] as u32;
            for i in 0..9u32 {
                let v = c.bus.read32(TRACK + 4 * i);
                c.bus.write32(dst.wrapping_add(4 * i), v);
            }
            answer(c, 0)
        };
        fake_subject_frame s07 OVERRIDE_0027C510 f_0027c510__generated |c| {
            let dst = c.g[A1][0] as u32;
            for i in 0..9u32 {
                let v = c.bus.read32(TRACK + 4 * i);
                c.bus.write32(dst.wrapping_add(4 * i), v);
            }
            answer(c, 0)
        };
        fake_rider s07 OVERRIDE_00279F18 f_00279f18__generated |c| {
            let v = c.bus.read64(ANS_RIDER64);
            answer64(c, v)
        };
        fake_rig_quad s01 OVERRIDE_0015F680 f_0015f680__generated |c| answer(c, QUAD);
        fake_wobble_target s01 OVERRIDE_00160028 f_00160028__generated |c| {
            let dst = c.g[A0][0] as u32;
            c.bus.write32(dst, c.f[12]);
            answer(c, 0)
        };
        fake_wobble_roll s01 OVERRIDE_00160130 f_00160130__generated |c| {
            let dst = c.g[A0][0] as u32;
            c.bus.write32(dst.wrapping_add(4), c.f[12]);
            answer(c, 0)
        };
        fake_atan s10 OVERRIDE_0031C228 f_0031c228__generated |c| {
            let x = FpuF32(c.f[12]);
            let y = x * fc(0.5) + fc(0.25);
            c.f[0] = y.0;
            answer(c, 0)
        };
        fake_sincos s10 OVERRIDE_0031BE50 f_0031be50__generated |c| {
            let x = FpuF32(c.f[12]);
            let sin = x * fc(0.75) - fc(0.125);
            let cos = x * fc(0.5) + fc(0.25);
            let sp = c.g[A0][0] as u32;
            let cp = c.g[A1][0] as u32;
            c.bus.write32(sp, sin.0);
            c.bus.write32(cp, cos.0);
            answer(c, 0)
        };
    }

    /// The `.lit4` constants both updates read (the degree/radian factors, the four atan2
    /// constant sets and the length / step factors), at their real gp-relative addresses.
    const LITS: &[(u32, u32)] = &[
        (0x64d0, 0x3c8e_fa36),
        (0x64cc, 0xbfc9_0fdb),
        (0x64c8, 0x3fc9_0fdb),
        (0x64c4, 0x4049_0fdb),
        (0x64c0, 0x4049_0fdb),
        (0x64bc, 0x3c8e_fa36),
        (0x64b8, 0xbfc9_0fdb),
        (0x64b4, 0x3fc9_0fdb),
        (0x64b0, 0x4049_0fdb),
        (0x64ac, 0x4049_0fdb),
        (0x64a8, 0x426f_ffff),
        (0x64a4, 0x3c88_8889),
        (0x64a0, 0xbfc9_0fdb),
        (0x649c, 0x3fc9_0fdb),
        (0x6498, 0x4049_0fdb),
        (0x6494, 0x4049_0fdb),
        (0x6490, 0xbfc9_0fdb),
        (0x648c, 0x3fc9_0fdb),
        (0x6488, 0x4049_0fdb),
        (0x6484, 0x4049_0fdb),
        (0x651c, 0x3c8e_fa36),
        (0x6518, 0xbfc9_0fdb),
        (0x6514, 0x3fc9_0fdb),
        (0x6510, 0x4049_0fdb),
        (0x650c, 0x4049_0fdb),
        (0x6508, 0xbfc9_0fdb),
        (0x6504, 0x3fc9_0fdb),
        (0x6500, 0x4049_0fdb),
        (0x64fc, 0x4049_0fdb),
    ];

    fn put_lits(c: &mut Cpu) {
        for &(off, bits) in LITS {
            put32(c, GAME_GP.wrapping_sub(off), bits);
        }
    }

    // --- ScriptCamController_StartScriptCamera boundary. -----------------------------------------

    /// Branches reached: every kind 0..3 (manual, target, subject, algorithmic allocation size and
    /// tag and constructor), the kind comparisons for values 4+ and negative / noncanonical
    /// high-word results of the channel-id callee (whole 64-bit v1), and the no-op default path.
    /// Not reached: callee unwind paths.
    #[test]
    fn script_cam_controller_start_script_camera_boundary() {
        fakes::boundary_mapped(
            a_script_cam_controller_start_script_camera,
            144,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0016_9190, 0);
                c.pc = 0x0016_9190;
                arm(c);
                fill(c, &mut r, THIS, 0x30 / 4);
                fill(c, &mut r, CAM_SCRIPT, 0x30 / 4);
                fill(c, &mut r, CAM_HOLDER, 0x10 / 4);
                put32(c, CAM_SCRIPT + CAMERA_SCRIPT_HOLDER, CAM_HOLDER);
                put32(c, CAM_HOLDER + CAMERA_CHANNEL_ID, CAM_CHANNEL);
                put32(c, CAM_CHANNEL, r.next_u32());
                let kind64 = match seed % 12 {
                    0 => 0u64,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 4,
                    5 => 0xffff_ffff_ffff_ffff,
                    6 => 0x7fff_ffff_ffff_ffff,
                    7 => 0x0000_0001_0000_0000,
                    8 => 0x0000_0001_0000_0001,
                    9 => 0x8000_0000_0000_0000,
                    10 => 0xffff_ffff,
                    _ => (r.next_u32() as u64) | ((r.next_u32() as u64) << 32),
                };
                c.bus.write64(ANS_KIND64, kind64);
                // Half the seeds: the script camera is a live typed object with wrong bytes
                // behind it.
                if (seed / 12) % 2 == 1 {
                    adopt_stale::<ScriptObjCamera>(c, CAM_SCRIPT);
                }
                args(c, &[THIS, CAM_SCRIPT]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- CameraTriggerList_ctor boundary. ---------------------------------------------------------

    fn new_trigger_ctor(c: &mut Cpu) {
        a_camera_trigger_list_ctor(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    /// A random first word cleared to zero; the returned `this` is stored whole 64-bit.
    #[test]
    fn camera_trigger_list_ctor_boundary() {
        fakes::boundary_mapped(
            new_trigger_ctor,
            80,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0016_bee8, 0);
                c.pc = 0x0016_bee8;
                let this = FIX + 0x100;
                put32(c, this, r.next_u32());
                args(c, &[this]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- AlgorithmicScriptCameraAlgo_Update boundary. ---------------------------------------------

    /// A rider pair at `rider`/`model`: front and up quads, the camera object's v-table (delta at
    /// `+0x28`, `RIG_FN` at `+0x2c`), the model pointer and the scale/rotation quad. Both scale
    /// and vectors are random.
    fn rider_fixture(
        c: &mut Cpu,
        r: &mut Rng,
        rider: u32,
        model: u32,
        front: [u32; 4],
        up: [u32; 4],
    ) {
        put_vec(c, rider + RIDER_FRONT, front);
        put_vec(c, rider + RIDER_UP, up);
        rq(c, r, model + MODEL_ROT);
        put32(c, rider + RIDER_MODEL, model);
        put32(c, rider + RIDER_CAMERA_OBJ, VT);
    }

    fn common_chain(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, SELF, 0x90 / 4);
        fill(c, r, SCRIPT, 0x80 / 4);
        fill(c, r, HOLDER, 0x10 / 4);
        fill(c, r, CAM, 0x20 / 4);
        fill(c, r, HEADER, 0x40 / 4);
        fill(c, r, TRACK, 0x30 / 4);
        rq(c, r, QUAD);
        put32(c, SELF + SC_SCRIPT_OBJ, SCRIPT);
        put32(c, SCRIPT + SCRIPT_OBJ_HOLDER, HOLDER);
        put32(c, HOLDER + HOLDER_CAMERA, CAM);
        put32(c, CAM + CAMERA_CONTEXT, r.next_u32());
        put32(c, GAME_GP.wrapping_sub(GP_SCRIPT_ENGINE), ENGINE);
        put32(c, GAME_GP.wrapping_sub(GP_SSX_APP), APP);
        put32(c, APP + APP_GAME, GAME);
        put32(c, GAME + GAME_RACE, RACE);
        put32(c, RACE + RACE_RIDERS, RIDER_B);
        // The rider camera object's virtual slot: zero, positive, negative and random aligned
        // `this` adjustments.
        let delta = match r.next_u32() % 4 {
            0 => 0i32,
            1 => 4,
            2 => -4,
            _ => (r.next_u32() as i16 as i32) & !3,
        };
        put16(c, VT + 0x28, delta as u32);
        put32(c, VT + 0x2c, RIG_FN);
    }

    /// The algorithmic update fixture: `mode = seed % 16`. Modes 0..7 hold world-relative, a zero
    /// blend, a large max step, zero front/up and a zero rider quad so `target` is the chosen old
    /// target and `pos` is zero; their old targets `(0,0,0)`, `(0,0,-1)`, `(0,0,1)`, `(0,-1,0.5)`,
    /// `(0,1,0.5)`, `(-1,-0.5,0.3)`, `(1,-0.5,0.3)` and `(1,0.5,-0.3)` make `t2 = pos - target`
    /// walk the yaw zero/positive/negative and x-negative y-positive/negative atan2 arms and the
    /// x48 zero-height z zero/positive/negative arms. Modes 8..15 use world-relative zero with
    /// front vectors `(0,0,0)`, `(0,0,1)`, `(0,0,-1)`, `(1,2,0.5)`, `(-1,2,0.5)`,
    /// `(-1,-2,-0.5)`, `(0,1,0.3)`, `(0,-1,-0.3)` for the length-zero / z sign / pitch x
    /// zero and negative arms; modes 11..13 use a negative max step to take the normalize arm.
    /// Subject-rider lookup returns zero on mode 8 and every fifth seed, and noncanonical high
    /// words on every seventh found seed. Not reached: the yaw `x < 0` correction when `x` is the
    /// non-negative front length (the pitch x < 0 arm is reached), the x48 `h < 0` correction
    /// when `h` is a non-negative length, and callee unwinds.
    fn algo_prepare(c: &mut Cpu, seed: u32) -> Rng {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0016_b180, 0);
        c.pc = 0x0016_b180;
        arm(c);
        put_lits(c);
        common_chain(c, &mut r);
        let mode = seed % 16;
        let controlled = mode < 8;
        let rider_zero = mode == 8 || seed % 5 == 0;
        let rider64 = if rider_zero {
            0u64
        } else if seed % 7 == 0 {
            RIDER_A as u64 | 0xdead_beef_0000_0000
        } else {
            RIDER_A as u64
        };
        c.bus.write64(ANS_RIDER64, rider64);

        let (fx, fy, fz) = match mode {
            8 => (0u32, 0u32, 0u32),
            9 => (0, 0, 1.0f32.to_bits()),
            10 => (0, 0, (-1.0f32).to_bits()),
            11 => (1.0f32.to_bits(), 2.0f32.to_bits(), 0.5f32.to_bits()),
            12 => ((-1.0f32).to_bits(), 2.0f32.to_bits(), 0.5f32.to_bits()),
            13 => (
                (-1.0f32).to_bits(),
                (-2.0f32).to_bits(),
                (-0.5f32).to_bits(),
            ),
            14 => (0, 1.0f32.to_bits(), 0.3f32.to_bits()),
            15 => (0, (-1.0f32).to_bits(), (-0.3f32).to_bits()),
            _ => (0, 0, 0),
        };
        let front = if controlled {
            [0, 0, 0, 0]
        } else {
            [fx, fy, fz, rf(&mut r)]
        };
        let up_a = if controlled {
            [0, 0, 0, 0]
        } else {
            [rf(&mut r), rf(&mut r), rf(&mut r), rf(&mut r)]
        };
        let up_b = if controlled {
            [0, 0, 0, 0]
        } else {
            [rf(&mut r), rf(&mut r), rf(&mut r), rf(&mut r)]
        };
        if controlled {
            put_vec(c, QUAD, [0, 0, 0, 0]);
        }
        rider_fixture(c, &mut r, RIDER_A, MODEL_A, front, up_a);
        rider_fixture(c, &mut r, RIDER_B, MODEL_B, front, up_b);

        for i in 0..9u32 {
            put32(c, TRACK + 4 * i, rf(&mut r));
        }
        put32(c, TRACK + 4 * 7, 0x3f00_0000); // r68 (focus)
        put32(c, TRACK + 4 * 8, 0xbf80_0000); // r6C (roll)
        if controlled {
            for i in 0..3u32 {
                put32(c, TRACK + 4 * i, 0);
            }
            for off in [SCRIPT_ROT_X, SCRIPT_ROT_Y, SCRIPT_ROT_Z] {
                put32(c, SCRIPT + off, 0);
            }
        }

        put32(c, HEADER + HDR_NEAR, rf(&mut r));
        put32(c, HEADER + HDR_FAR, rf(&mut r));
        put8(
            c,
            HEADER + HDR_SUBJECT_ALGORITHMIC,
            pick(&mut r, &[0, 1, 0x7f, 0x80, 0xff]),
        );
        if controlled {
            put32(c, HEADER + HDR_BLEND, 0);
            put32(c, HEADER + HDR_MAX_STEP, 10000.0f32.to_bits());
            put8(c, HEADER + HDR_WORLD_RELATIVE, 1);
        } else {
            let blend = pickf(&mut r, &[0.0, 1.0, 0.5, -1.0, 2.0]);
            put32(c, HEADER + HDR_BLEND, blend);
            let max_step = if (11..=13).contains(&mode) {
                (-1.0f32).to_bits()
            } else {
                10000.0f32.to_bits()
            };
            put32(c, HEADER + HDR_MAX_STEP, max_step);
            put8(c, HEADER + HDR_WORLD_RELATIVE, 0);
            // Make the target / position difference nonzero on most random seeds.
            if seed % 3 == 0 {
                rq(c, &mut r, SELF + SC_TARGET);
            }
        }
        if controlled {
            let target = match mode {
                0 => [0.0f32, 0.0, 0.0],
                1 => [0.0, 0.0, -1.0],
                2 => [0.0, 0.0, 1.0],
                3 => [0.0, -1.0, 0.5],
                4 => [0.0, 1.0, 0.5],
                5 => [-1.0, -0.5, 0.3],
                6 => [1.0, -0.5, 0.3],
                _ => [1.0, 0.5, -0.3],
            };
            put_vec(
                c,
                SELF + SC_TARGET,
                [
                    target[0].to_bits(),
                    target[1].to_bits(),
                    target[2].to_bits(),
                    1.0f32.to_bits(),
                ],
            );
        }
        // Half the seeds: the script camera is a live typed object with wrong bytes behind it.
        if (seed / 16) % 2 == 1 {
            adopt_stale::<ScriptObjCamera>(c, SCRIPT);
        }
        // Half the seeds (crossed with the camera's): the camera's script entity is typed.
        if (seed / 32) % 2 == 1 {
            adopt_stale::<ScriptPlayerEntity>(c, CAM);
        }
        args(c, &[SELF]);
        r
    }

    #[test]
    fn algorithmic_script_camera_algo_update_boundary() {
        fakes::boundary_mapped(
            a_algorithmic_script_camera_algo_update,
            192,
            &|c, seed| {
                let _ = algo_prepare(c, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SubjectScriptCameraAlgo_Update boundary. -------------------------------------------------

    /// The subject update fixture: `mode = seed % 16`. Modes 0..7 use the identity base matrix,
    /// zero front/up and a zero rider quad, and set `(ox, oy, oz)` so `t2 = pos - target` is
    /// `(0,0,0)`, `(0,0,1)`, `(0,0,-1)`, `(0,1,0.5)`, `(0,-1,0.5)`, `(1,0.5,0.3)`,
    /// `(-1,0.5,0.3)` and `(-1,-0.5,-0.3)`: all yaw zero / positive / negative / x-negative arms
    /// and the x48 zero-height z arms (with non-zero-height arms in modes 3..7). Modes 8..15 use
    /// random matrices, vectors, scales, frame tracks and targets for the matrix product. The
    /// subject
    /// rider lookup returns zero on mode 8 and every fifth seed (falling back to the app chain)
    /// and noncanonical high words on every seventh found seed; the v-table delta varies over
    /// zero, positive, negative and random aligned values. Not reached: the x48 `h < 0`
    /// correction when `h` is a non-negative length, and callee unwinds.
    fn subject_prepare(c: &mut Cpu, seed: u32) -> Rng {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0016_a510, 0);
        c.pc = 0x0016_a510;
        arm(c);
        put_lits(c);
        common_chain(c, &mut r);
        let mode = seed % 16;
        let controlled = mode < 8;
        let rider_zero = mode == 8 || seed % 5 == 0;
        let rider64 = if rider_zero {
            0u64
        } else if seed % 7 == 0 {
            RIDER_A as u64 | 0xdead_beef_0000_0000
        } else {
            RIDER_A as u64
        };
        c.bus.write64(ANS_RIDER64, rider64);
        let front_a = if controlled {
            [0, 0, 0, 0]
        } else {
            [rf(&mut r), rf(&mut r), rf(&mut r), rf(&mut r)]
        };
        let front_b = if controlled {
            [0, 0, 0, 0]
        } else {
            [rf(&mut r), rf(&mut r), rf(&mut r), rf(&mut r)]
        };
        let up_a = if controlled {
            [0, 0, 0, 0]
        } else {
            [rf(&mut r), rf(&mut r), rf(&mut r), rf(&mut r)]
        };
        let up_b = if controlled {
            [0, 0, 0, 0]
        } else {
            [rf(&mut r), rf(&mut r), rf(&mut r), rf(&mut r)]
        };
        if controlled {
            put_vec(c, QUAD, [0, 0, 0, 0]);
            let one = 1.0f32.to_bits();
            let zero = 0u32;
            put_vec(c, SCRIPT + SCRIPT_MATRIX, [one, zero, zero, zero]);
            put_vec(c, SCRIPT + SCRIPT_MATRIX + 0x10, [zero, one, zero, zero]);
            put_vec(c, SCRIPT + SCRIPT_MATRIX + 0x20, [zero, zero, one, zero]);
            put_vec(c, SCRIPT + SCRIPT_MATRIX + 0x30, [zero, zero, zero, one]);
        }
        rider_fixture(c, &mut r, RIDER_A, MODEL_A, front_a, up_a);
        rider_fixture(c, &mut r, RIDER_B, MODEL_B, front_b, up_b);

        for i in 0..9u32 {
            put32(c, TRACK + 4 * i, rf(&mut r));
        }
        put32(c, TRACK + 4 * 7, 0x3f00_0000);
        put32(c, TRACK + 4 * 8, 0xbf80_0000);
        put32(c, HEADER + HDR_NEAR, rf(&mut r));
        put32(c, HEADER + HDR_FAR, rf(&mut r));
        put8(
            c,
            HEADER + HDR_SUBJECT_SUBJECT,
            pick(&mut r, &[0, 1, 0x7f, 0x80, 0xff]),
        );
        if controlled {
            let t2 = match mode {
                0 => [0.0f32, 0.0, 0.0],
                1 => [0.0, 0.0, 1.0],
                2 => [0.0, 0.0, -1.0],
                3 => [0.0, 1.0, 0.5],
                4 => [0.0, -1.0, 0.5],
                5 => [1.0, 0.5, 0.3],
                6 => [-1.0, 0.5, 0.3],
                _ => [-1.0, -0.5, -0.3],
            };
            // target = [ox, oy, oz, old_w], pos = 0, so t2 = -target.
            put32(c, TRACK + 0, (-t2[0]).to_bits());
            put32(c, TRACK + 4, (-t2[1]).to_bits());
            put32(c, TRACK + 8, (-t2[2]).to_bits());
            put32(c, SELF + SC_TARGET_W, 1.0f32.to_bits());
        }
        // Half the seeds: the script camera is a live typed object with wrong bytes behind it.
        if (seed / 16) % 2 == 1 {
            adopt_stale::<ScriptObjCamera>(c, SCRIPT);
        }
        // Half the seeds (crossed with the camera's): the camera's script entity is typed.
        if (seed / 32) % 2 == 1 {
            adopt_stale::<ScriptPlayerEntity>(c, CAM);
        }
        args(c, &[SELF]);
        r
    }

    #[test]
    fn subject_script_camera_algo_update_boundary() {
        fakes::boundary_mapped(
            a_subject_script_camera_algo_update,
            192,
            &|c, seed| {
                let _ = subject_prepare(c, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
