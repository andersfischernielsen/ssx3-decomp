//! `src/camera/trigger/cameratriggerfactory.cpp`, native (cluster n32, list
//! `list-n32-camera-cameratriggerfactory-1`): the chase-camera constructor, the camera trigger
//! action readers, the sphere/box trigger bounds and sphere point test, `Vec3_MaxComponent`, and
//! the bounded camera algorithm's constructors and reset.
//!
//! The objects and globals stay in guest RAM where the register-level code still reads them,
//! through named offsets. Calls into code that is still register-level (the camera algorithm
//! bases, the vector constructor, the heading getters/ring clear, the serializer reads, the trig
//! helper and the virtual reset calls) stay `gcall`s / `icall`s by address so the call logs
//! match the old bodies'.
//!
//! Floats: FPU arithmetic goes through [`FpuF32`] in the old operation order, and the VU0 macro
//! code of `CameraSphereTrigger_ContainsPoint` goes through [`VuF32`] lane by lane in the old
//! instruction order (`mul`, then the `mula`/`madda`/`madd` chain). The `Math_SinCos` result
//! pairs are lent guest memory (`scratch::lend`) because the legacy callee writes through its
//! pointers.
//!
//! Not reproduced on purpose: cycle charges, stack frames (only the lent `Math_SinCos` words),
//! VU0 register/accumulator/quad leftovers, FCC leftovers and the scratch values the old
//! bodies left in registers (including the stale `a1` of the reset's first virtual call).

use crate::abi::{arg, ret, set_fret, set_ret};
use crate::call::{Unwound, gcall};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::race::{ChaseAlgorithm, Rider, read_rider, with_chase};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

/// `cRider::mPosition`: where the rider's position getter points, the point the camera
/// triggers test.
const RIDER_POSITION: u32 = 0x110;

// --- Guest functions still called by address. ------------------------------------------------

/// `Vec3_ctor(vec)` (a three-float vector constructor).
const VEC3_CTOR: u32 = 0x0031_d5e8;
/// Serializer reads: 32-bit word into `*a1`, its variant, and a 3-float vector.
const READ_U32: u32 = 0x002d_2510;
const READ_U32_2: u32 = 0x002d_2558;
const READ_VEC3: u32 = 0x002d_25a0;

// --- Guest data. -------------------------------------------------------------------------------

/// `gp` as the game runs (globals are addressed relative to it).
const GP_BASE: u32 = 0x004a_30f0;

// The `.data` / `.lit4` vectors read by the code.
const DEFAULT_AXIS: u32 = 0x004f_f130;
const ZERO_VEC: u32 = 0x004f_f120;
const IDENTITY_MTX: u32 = 0x004f_f1a0;
const AXIS_Z: u32 = 0x004f_f160;
const AXIS_Y: u32 = 0x004f_f150;
const AXIS_X: u32 = 0x004f_f140;

// A chase / bounded camera algorithm object (and its base class).
const ALGO_TAG: u32 = 0xc;
const ALGO_VTABLE: u32 = 0x10;
const ALGO_AXIS: u32 = 0x40;
const ALGO_FIELD_50: u32 = 0x50;
const ALGO_FIELD_54: u32 = 0x54;
const ALGO_FIELD_58: u32 = 0x58;
const ALGO_FIELD_5C: u32 = 0x5c;
const ALGO_FIELD_60: u32 = 0x60;
const ALGO_FIELD_64: u32 = 0x64;
const ALGO_FIELD_68: u32 = 0x68;
const ALGO_FIELD_6C: u32 = 0x6c;
const ALGO_FIELD_70: u32 = 0x70;
const ALGO_FIELD_74: u32 = 0x74;
const ALGO_FIELD_78: u32 = 0x78;
const ALGO_FIELD_80: u32 = 0x80;
const ALGO_SPLINE_304: u32 = 0x304;
const ALGO_SPLINE_310: u32 = 0x310;
const ALGO_SPLINE_31C: u32 = 0x31c;
const ALGO_SPLINE_328: u32 = 0x328;
const ALGO_SPLINE_334: u32 = 0x334;
const ALGO_HEADING_RING: u32 = 0x340;

/// Vtables (addresses in the image, written as raw words).
const CHASE_ALGORITHM_VTABLE: u32 = 0x0045_bbc0;
const BOUNDED_BASE_VTABLE: u32 = 0x0045_c4c8;
const BOUNDED_VTABLE: u32 = 0x0045_c458;

/// A camera trigger: position, Euler angles, radii / scale and its target record.
const TRIGGER_POS: u32 = 0x0;
const TRIGGER_ANGLE_0: u32 = 0xc;
const TRIGGER_ANGLE_1: u32 = 0x10;
const TRIGGER_ANGLE_2: u32 = 0x14;
const TRIGGER_SCALE: u32 = 0x18;
const TRIGGER_SCALE_Y: u32 = 0x1c;
const TRIGGER_SCALE_Z: u32 = 0x20;

/// `CameraTrigger_ReadActionType1` action record offsets.
const ACT_TYPE: u32 = 0x0;
const ACT_FIELD_8: u32 = 0x8;
const ACT_FIELD_C: u32 = 0xc;
const ACT_FIELD_10: u32 = 0x10;
const ACT_FIELD_14: u32 = 0x14;
const ACT_FIELD_18: u32 = 0x18;
const ACT_FIELD_1C: u32 = 0x1c;
const ACT_FIELD_20: u32 = 0x20;
const ACT_FIELD_24: u32 = 0x24;
const ACT_FIELD_28: u32 = 0x28;

/// The virtual method table of a reset's bound object and of the algorithm itself.
const OBJ_VTABLE: u32 = 0x10;
const OBJ_OWNER: u32 = 0x30;
const OWNER_OBJ: u32 = 0x4;
const OWNER_BOUND: u32 = 0x6c0;
const VT_SELF_RESET: u32 = 0x18;
const VT_SELF_RESET_FN: u32 = 0x1c;
const VT_BOUND_GET: u32 = 0x38;
const VT_BOUND_GET_FN: u32 = 0x3c;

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

fn wrf_quad(c: &mut Cpu, a: u32, v: [FpuF32; 4]) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

/// `v * [rows]` as the VU0 `mula` / `madda` / `madd` chain builds a row: one lane at a time.
fn vmat_row(rows: &[V4; 4], v: V4) -> V4 {
    let mut out = [VuF32::ZERO; 4];
    for (l, o) in out.iter_mut().enumerate() {
        let acc = rows[0][l] * v[0];
        let acc = VuF32::madd(acc, rows[1][l], v[1]);
        let acc = VuF32::madd(acc, rows[2][l], v[2]);
        *o = VuF32::madd(acc, rows[3][l], v[3]);
    }
    out
}

/// `mul_matrix(dst, m, n)`: the old body's `n * m` (each output row is a row combination of
/// `m` weighted by the matching row of `n`).
fn vu_mat_mul(m: &[V4; 4], n: &[V4; 4]) -> [V4; 4] {
    [
        vmat_row(m, n[0]),
        vmat_row(m, n[1]),
        vmat_row(m, n[2]),
        vmat_row(m, n[3]),
    ]
}

fn vu_scale_row(row: V4, s: VuF32) -> V4 {
    [row[0] * s, row[1] * s, row[2] * s, row[3] * s]
}

/// The Rodrigues rotation matrix the old body builds from `sin` / `cos` and an axis, its two
/// FPU products left in `f12`/`f13` (the caller keeps them for the next call's stale lane).
fn axis_rotation(axis: [FpuF32; 3], sin: FpuF32, cos: FpuF32) -> ([V4; 4], FpuF32, FpuF32) {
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
    (
        [
            [VuF32(r00.0), VuF32(r01.0), VuF32(r02.0), z],
            [VuF32(r10.0), VuF32(r11.0), VuF32(r12.0), z],
            [VuF32(r20.0), VuF32(r21.0), VuF32(r22.0), z],
            [z, z, z, VuF32::ONE],
        ],
        s_ax,
        s_az,
    )
}

/// `Math_SinCos` with the angle in `f12` and the (optional) stale `f13` set. The two results are
/// read back from the lent words it writes through its pointers.
fn sincos_call(c: &mut Cpu, angle: FpuF32, f13: Option<FpuF32>) -> R<(FpuF32, FpuF32)> {
    c.f[12] = angle.0;
    if let Some(v) = f13 {
        c.f[13] = v.0;
    }
    lend(c, 0x10, |c, at| -> R<(FpuF32, FpuF32)> {
        ssx3_game_util::math_sincos::call_sin_cos(c, at, at.wrapping_add(4), c.f[12])?;
        Ok((rdf(c, at), rdf(c, at.wrapping_add(4))))
    })
}

// --- The chase camera constructor. ------------------------------------------------------------

/// `ChaseCameraAlgorithm* ChaseCameraAlgorithm_ctor(ChaseCameraAlgorithm* this)` (0x162318):
/// build the rider camera base, install the chase vtable, build the five spline vectors, read
/// and then overwrite the three heading constants, clear the heading ring, and initialise the
/// chase fields (axis quad, zero vectors, speed windows and damping constants).
pub fn chase_camera_algorithm_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    crate::camera::call_rider_camera_algorithm_ctor(c, this)?;
    wr32(c, this + ALGO_VTABLE, CHASE_ALGORITHM_VTABLE);
    for off in [
        ALGO_SPLINE_304,
        ALGO_SPLINE_310,
        ALGO_SPLINE_31C,
        ALGO_SPLINE_328,
        ALGO_SPLINE_334,
    ] {
        gcall(c, VEC3_CTOR, [this.wrapping_add(off)])?;
    }
    // Every chase algorithm (the camera's own, the controller's subclasses, the front end's
    // stack-local ones) is a typed object from here on, until its destructor.
    c.object::<ChaseAlgorithm>(this);
    // The old body leaves `a0` at `this + 0x334` from the last vector call; the getters ignore
    // it, but passing it keeps the call journal identical.
    let _stale = this.wrapping_add(ALGO_SPLINE_334);
    crate::camera::call_chase_camera_algorithm_default_heading_p(c)?;
    let p = c.f[0];
    with_chase(c, this, |a| a.pid_proportion = p);
    crate::camera::call_chase_camera_algorithm_default_heading_i(c)?;
    let i = c.f[0];
    with_chase(c, this, |a| a.pid_error_history = i);
    crate::camera::call_chase_camera_algorithm_default_heading_d(c)?;
    let d = c.f[0];
    with_chase(c, this, |a| a.pid_derivative = d);
    crate::camera::call_chase_camera_algorithm_clear_heading_ring(
        c,
        this.wrapping_add(ALGO_HEADING_RING),
        0,
    )?;

    let axis = rdq(c, DEFAULT_AXIS).map(|v| v.0);
    let zero = rdq(c, ZERO_VEC).map(|v| v.0);
    let fov = rd32(c, GP_BASE.wrapping_sub(0x6b08));
    let heading_380 = rd32(c, GP_BASE.wrapping_sub(0x6b00));
    let heading_388 = rd32(c, GP_BASE.wrapping_sub(0x6b04));
    with_chase(c, this, |a| {
        a.position = axis;
        a.pitch = 0;
        a.algorithm_type = 0x54;
        a.heading = 0;
        a.roll = 0;
        a.last_dist = 0x4348_0000; // 200.0
        a.last_view_scalar = FpuF32::ONE.0; // 1.0
        a.seconds_since_handplant = 0x4120_0000; // 10.0
        a.last_vel_lookahead = zero;
        a.frames_since_handplant = 0x1388;
        a.last_drop = 0;
        a.last_pitch = 0; // the zero word just stored at +0x54
        a.last_height = 0;
        a.doing_half_pipe_cam = 0;
        a.half_pipe_cam_initialized = 0;
        a.last_rail_move = zero;
        a.last_half_pipe_move = zero;
        a.last_half_pipe_dist_correction = zero;
        a.fov = fov;
        a.pid_proportion = heading_380;
        a.pid_error_history = 0;
        a.pid_derivative = heading_388;
    });
    Ok(this)
}

// --- The trigger action readers. --------------------------------------------------------------

/// `int CameraTrigger_ReadActionType1(CameraTrigger* reader, int* out)` (0x1714e8): store the
/// action type 1 and sum the six float fields, the uint field and the three-float target point.
pub fn camera_trigger_read_action_type1(c: &mut Cpu, reader: u32, out: u32) -> R<u32> {
    wr32(c, out + ACT_TYPE, 1);
    let mut n = 0u32;
    for off in [
        ACT_FIELD_C,
        ACT_FIELD_10,
        ACT_FIELD_14,
        ACT_FIELD_18,
        ACT_FIELD_1C,
        ACT_FIELD_20,
    ] {
        n = n.wrapping_add(gcall(c, READ_U32, [reader, out.wrapping_add(off)])?);
    }
    n = n.wrapping_add(gcall(
        c,
        READ_U32_2,
        [reader, out.wrapping_add(ACT_FIELD_24)],
    )?);
    n = n.wrapping_add(gcall(
        c,
        READ_VEC3,
        [reader, out.wrapping_add(ACT_FIELD_28)],
    )?);
    Ok(n)
}

/// `int CameraTrigger_ReadActionType0(void* reader, void* out)` (0x1715a0): store the action
/// type 0 and sum the serialized float (`out + 0xc`) and uint (`out + 8`) reads.
pub fn camera_trigger_read_action_type0(c: &mut Cpu, reader: u32, out: u32) -> R<u32> {
    wr32(c, out + ACT_TYPE, 0);
    let n = gcall(c, READ_U32, [reader, out.wrapping_add(ACT_FIELD_C)])?;
    let m = gcall(c, READ_U32_2, [reader, out.wrapping_add(ACT_FIELD_8)])?;
    Ok(n.wrapping_add(m))
}

/// `int CameraTrigger_ReadActionType2(CameraTrigger* reader, u32* out)` (0x1715f8): store the
/// action type 2 and sum the five serialized words written at `out + 0xc .. + 0x1c`.
pub fn camera_trigger_read_action_type2(c: &mut Cpu, reader: u32, out: u32) -> R<u32> {
    wr32(c, out + ACT_TYPE, 2);
    let mut n = 0u32;
    for off in [
        ACT_FIELD_C,
        ACT_FIELD_10,
        ACT_FIELD_14,
        ACT_FIELD_18,
        ACT_FIELD_1C,
    ] {
        n = n.wrapping_add(gcall(c, READ_U32, [reader, out.wrapping_add(off)])?);
    }
    Ok(n)
}

/// `int CameraTrigger_ReadActionType3(void* self, int* out)` (0x171680): store the action type
/// 3 and return 0.
pub fn camera_trigger_read_action_type3(c: &mut Cpu, out: u32) {
    wr32(c, out + ACT_TYPE, 3);
}

// --- The trigger bounds. ----------------------------------------------------------------------

/// The value core of `CameraSphereTrigger_GetBounds` / `CameraBoxTrigger_GetBounds` (0x1721c0 /
/// 0x172840): the expanded AABB of the trigger `src` as eight float words, `(min xyz, 1.0, max
/// xyz, 1.0)`: centre at `src + 0`, `+4`, `+8`, radius the largest component of the scale at
/// `src + 0x18` (`Vec3_MaxComponent`, still a register-level call). Reads only; the adapters
/// store it.
pub fn camera_trigger_get_bounds_value(c: &mut Cpu, src: u32) -> R<[u32; 8]> {
    call_vec3_max_component(c, src.wrapping_add(TRIGGER_SCALE))?;
    let radius = FpuF32(c.f[0]);
    let x = rdf(c, src);
    let y = rdf(c, src + 4);
    let z = rdf(c, src + 8);
    let one = FpuF32::ONE;
    Ok([
        (x - radius).0,
        (y - radius).0,
        (z - radius).0,
        one.0,
        (x + radius).0,
        (y + radius).0,
        (z + radius).0,
        one.0,
    ])
}

/// `CameraSphereTrigger_GetBounds` / `CameraBoxTrigger_GetBounds` (0x1721c0 / 0x172840): the
/// hidden-return body writes the [`camera_trigger_get_bounds_value`] AABB to `out` (`a0`) from
/// the trigger `src` (`a1`): `out + 0` receives `(min, 1.0)`, `out + 0x10` `(max, 1.0)`.
/// Returns `out`.
fn camera_trigger_get_bounds(c: &mut Cpu, out: u32, src: u32) -> R<u32> {
    let b = camera_trigger_get_bounds_value(c, src)?;
    let q = |i: usize| {
        [
            FpuF32(b[i]),
            FpuF32(b[i + 1]),
            FpuF32(b[i + 2]),
            FpuF32(b[i + 3]),
        ]
    };
    wrf_quad(c, out.wrapping_add(0x10), q(4));
    wrf_quad(c, out, q(0));
    Ok(out)
}

/// `void CameraSphereTrigger_GetBounds(CameraTrigger*, Bounds*)` (0x1721c0).
pub fn camera_sphere_trigger_get_bounds(c: &mut Cpu, out: u32, src: u32) -> R<u32> {
    camera_trigger_get_bounds(c, out, src)
}

/// `void CameraBoxTrigger_GetBounds(CameraTrigger*, Bounds*)` (0x172840).
pub fn camera_box_trigger_get_bounds(c: &mut Cpu, out: u32, src: u32) -> R<u32> {
    camera_trigger_get_bounds(c, out, src)
}

// --- The sphere trigger point test. -----------------------------------------------------------

/// `bool CameraSphereTrigger_ContainsPoint(CameraSphereTrigger* self, Vec4* p)` (0x172278):
/// unscale and unrotate `p - self->pos` by the trigger's radii and angles, invert the matrix
/// and test whether the result lies in the unit sphere (`x^2 + y^2 + z^2 <= 1`). The three
/// rotations are about `0x4ff160`, `0x4ff150` and `0x4ff140` with the negated fields at
/// `+0xc`, `+0x14` and `+0x10`.
pub fn camera_sphere_trigger_contains_point(c: &mut Cpu, trigger: u32, point: u32) -> R<u32> {
    let identity = [
        rdq(c, IDENTITY_MTX),
        rdq(c, IDENTITY_MTX + 0x10),
        rdq(c, IDENTITY_MTX + 0x20),
        rdq(c, IDENTITY_MTX + 0x30),
    ];
    // m = identity * scale(1/rx, 1/ry, 1/rz, 1).
    let inv_x = FpuF32::ONE.div(rdf(c, trigger + TRIGGER_SCALE));
    let inv_y = FpuF32::ONE.div(rdf(c, trigger + TRIGGER_SCALE_Y));
    let inv_z = FpuF32::ONE.div(rdf(c, trigger + TRIGGER_SCALE_Z));
    let scale = [VuF32(inv_x.0), VuF32(inv_y.0), VuF32(inv_z.0), VuF32::ONE];
    let mut m = [
        vu_scale_row(identity[0], scale[0]),
        vu_scale_row(identity[1], scale[1]),
        vu_scale_row(identity[2], scale[2]),
        vu_scale_row(identity[3], scale[3]),
    ];
    let angle = -rdf(c, trigger + TRIGGER_ANGLE_0);
    let (sin, cos) = sincos_call(c, angle, None)?;
    let axis = [rdf(c, AXIS_Z), rdf(c, AXIS_Z + 4), rdf(c, AXIS_Z + 8)];
    let (rot, _s_ax, s_az) = axis_rotation(axis, sin, cos);
    m = vu_mat_mul(&m, &rot);

    let angle = -rdf(c, trigger + TRIGGER_ANGLE_2);
    let (sin, cos) = sincos_call(c, angle, Some(s_az))?;
    let axis = [rdf(c, AXIS_Y), rdf(c, AXIS_Y + 4), rdf(c, AXIS_Y + 8)];
    let (rot, _s_ax, s_az) = axis_rotation(axis, sin, cos);
    m = vu_mat_mul(&m, &rot);

    let angle = -rdf(c, trigger + TRIGGER_ANGLE_1);
    let (sin, cos) = sincos_call(c, angle, Some(s_az))?;
    let axis = [rdf(c, AXIS_X), rdf(c, AXIS_X + 4), rdf(c, AXIS_X + 8)];
    let (rot, _s_ax, _s_az) = axis_rotation(axis, sin, cos);
    m = vu_mat_mul(&m, &rot);

    // The translation row replaces the matrix's fourth row.
    let px = rdf(c, trigger + TRIGGER_POS);
    let py = rdf(c, trigger + TRIGGER_POS + 4);
    let pz = rdf(c, trigger + TRIGGER_POS + 8);
    let translate = [VuF32((-px).0), VuF32((-py).0), VuF32((-pz).0), VuF32::ONE];
    m[3] = vmat_row(&m, translate);

    let pt = point_at(c, point);
    let q = vmat_row(&m, pt);
    let fx = FpuF32(q[0].0);
    let fy = FpuF32(q[1].0);
    let fz = FpuF32(q[2].0);
    let x2 = fx * fx;
    let y2 = fy * fy;
    let z2 = fz * fz;
    let sum = x2 + y2;
    let sum = sum + z2;
    Ok(sum.le(FpuF32::ONE) as u32)
}

/// The point `p` of the test: in the game the rider's position (`&rider.position`, the typed
/// field when a typed rider lives there), else the quadword read through a window (a quadword
/// load ignores the low four address bits).
fn point_at(c: &mut Cpu, point: u32) -> V4 {
    let rider = point.wrapping_sub(RIDER_POSITION);
    if point & 15 == 0 && c.live_object::<Rider>(rider).is_some() {
        read_rider(c, rider, |r| r.position).map(|f| VuF32(f.to_bits()))
    } else {
        c.peek_at(&[point], |c| rdq(c, point))
    }
}

// --- The vector max. --------------------------------------------------------------------------

/// `float Vec3_MaxComponent(const Vec3* v)` (0x1731c0): the largest of the three components,
/// with the old body's branch structure and PS2 total-order comparisons.
pub fn vec3_max_component(c: &mut Cpu, v: u32) -> FpuF32 {
    let x = rdf(c, v);
    let y = rdf(c, v + 4);
    let y_lt_x = y.lt(x);
    let z = rdf(c, v + 8);
    if !y_lt_x {
        if z.lt(y) { y } else { z }
    } else if z.lt(x) {
        x
    } else {
        z
    }
}

// --- The bounded camera algorithm. ------------------------------------------------------------

/// `void* BoundedCameraAlgorithmBase_ctor(BoundedCameraAlgorithmBase* this)` (0x173208): run
/// the rider-camera constructor, install the base vtable and the bounded-camera tuning words.
pub fn bounded_camera_algorithm_base_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    crate::camera::call_rider_camera_algorithm_ctor(c, this)?;
    let gp_a = rd32(c, GP_BASE.wrapping_sub(0x6434));
    let gp_b = rd32(c, GP_BASE.wrapping_sub(0x6430));
    let gp_c = rd32(c, GP_BASE.wrapping_sub(0x642c));
    wr32(c, this + ALGO_VTABLE, BOUNDED_BASE_VTABLE);
    wrf(c, this + ALGO_FIELD_58, FpuF32(gp_a));
    wrf(c, this + ALGO_FIELD_5C, FpuF32(gp_b));
    wrf(c, this + ALGO_FIELD_60, FpuF32(gp_c));
    wrf(c, this + ALGO_FIELD_64, FpuF32(0x40a0_0000)); // 5.0
    wrf(c, this + ALGO_FIELD_68, FpuF32(0x4120_0000)); // 10.0
    wrf(c, this + ALGO_FIELD_6C, FpuF32(0x428c_0000)); // 70.0
    wrf(c, this + ALGO_FIELD_70, FpuF32(0x43c8_0000)); // 400.0
    wrf(c, this + ALGO_FIELD_78, FpuF32(0x41a0_0000)); // 20.0
    wr32(c, this + ALGO_FIELD_74, 0);
    let axis = rdq(c, DEFAULT_AXIS);
    wr32(c, this + ALGO_TAG, 0x5a);
    wrq(c, this + ALGO_AXIS, axis);
    wr32(c, this + ALGO_FIELD_54, 0);
    wr32(c, this + ALGO_FIELD_50, 0);
    Ok(this)
}

/// Call `target(a0)` and keep all 64 bits of the callee's `v0` (the old body forwards the whole
/// register, including into the reset's second virtual call).
fn call_one_full(c: &mut Cpu, target: u32, a0: u32) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&[sx(a0), 0, 0, 0]))?.v0)
}

/// Call `target(a0, a1)` with the whole 64-bit `a1` and keep all 64 bits of `v0`.
fn call_two_full(c: &mut Cpu, target: u32, a0: u32, a1: u64) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&[sx(a0), a1, 0, 0]))?.v0)
}

/// `void* BoundedCameraAlgorithmBase_Reset(BoundedCameraAlgorithmBase* self)` (0x173678):
/// `vt[3].fn(self + vt[3].delta, bound->vt[7].fn(bound + vt[7].delta))`, where the bound is
/// `*(*(self + 0x30) + 4) + 0x6c0`.
pub fn bounded_camera_algorithm_base_reset(c: &mut Cpu, this: u32) -> R<u64> {
    let vt = rd32(c, this + OBJ_VTABLE);
    let owner_wrapper = rd32(c, this + OBJ_OWNER);
    let delta = c.lh(vt.wrapping_add(VT_SELF_RESET)) as u32;
    let self_this = this.wrapping_add(delta);
    let owner = rd32(c, owner_wrapper.wrapping_add(OWNER_OBJ));
    let bound = owner.wrapping_add(OWNER_BOUND);
    let bound_vt = rd32(c, bound);
    let bound_delta = c.lh(bound_vt.wrapping_add(VT_BOUND_GET)) as u32;
    let bound_fn = rd32(c, bound_vt.wrapping_add(VT_BOUND_GET_FN));
    let first = call_one_full(c, bound_fn, bound.wrapping_add(bound_delta))?;
    let reset_fn = rd32(c, vt.wrapping_add(VT_SELF_RESET_FN));
    call_two_full(c, reset_fn, self_this, first)
}

/// `void* BoundedCameraAlgorithm_ctor(BoundedCameraAlgorithm* this)` (0x174190): run the
/// bounded base constructor and install the class vtable, tag 0x5b and its cleared fields.
pub fn bounded_camera_algorithm_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    call_bounded_camera_algorithm_base_ctor(c, this)?;
    wr32(c, this + ALGO_TAG, 0x5b);
    wr32(c, this + ALGO_VTABLE, BOUNDED_VTABLE);
    wr32(c, this + ALGO_FIELD_80, 0);
    wr32(c, this + ALGO_FIELD_74, 0);
    Ok(this)
}

// --- Adapters. --------------------------------------------------------------------------------

fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_chase_camera_algorithm_ctor(c: &mut Cpu) {
    adapt(c, e_chase_camera_algorithm_ctor)
}

fn e_chase_camera_algorithm_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(chase_camera_algorithm_ctor(c, a.w(0))?))
}

fn a_camera_trigger_read_action_type1(c: &mut Cpu) {
    adapt(c, e_camera_trigger_read_action_type1)
}

fn e_camera_trigger_read_action_type1(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(camera_trigger_read_action_type1(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_camera_trigger_read_action_type0(c: &mut Cpu) {
    adapt(c, e_camera_trigger_read_action_type0)
}

fn e_camera_trigger_read_action_type0(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(camera_trigger_read_action_type0(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_camera_trigger_read_action_type2(c: &mut Cpu) {
    adapt(c, e_camera_trigger_read_action_type2)
}

fn e_camera_trigger_read_action_type2(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(camera_trigger_read_action_type2(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_camera_trigger_read_action_type3(c: &mut Cpu) {
    camera_trigger_read_action_type3(c, arg(c, 1));
    set_ret(c, 0);
    ret(c);
}

fn a_camera_sphere_trigger_get_bounds(c: &mut Cpu) {
    adapt(c, e_camera_sphere_trigger_get_bounds)
}

fn e_camera_sphere_trigger_get_bounds(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(camera_sphere_trigger_get_bounds(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_camera_sphere_trigger_contains_point(c: &mut Cpu) {
    adapt(c, e_camera_sphere_trigger_contains_point)
}

fn e_camera_sphere_trigger_contains_point(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(camera_sphere_trigger_contains_point(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_camera_box_trigger_get_bounds(c: &mut Cpu) {
    adapt(c, e_camera_box_trigger_get_bounds)
}

fn e_camera_box_trigger_get_bounds(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(camera_box_trigger_get_bounds(c, a.w(0), a.w(1))?))
}

fn a_vec3_max_component(c: &mut Cpu) {
    adapt(c, e_vec3_max_component)
}

fn e_vec3_max_component(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(vec3_max_component(c, a.w(0))))
}

fn a_bounded_camera_algorithm_base_ctor(c: &mut Cpu) {
    adapt(c, e_bounded_camera_algorithm_base_ctor)
}

fn e_bounded_camera_algorithm_base_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(bounded_camera_algorithm_base_ctor(c, a.w(0))?))
}

fn a_bounded_camera_algorithm_base_reset(c: &mut Cpu) {
    adapt(c, e_bounded_camera_algorithm_base_reset)
}

fn e_bounded_camera_algorithm_base_reset(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(bounded_camera_algorithm_base_reset(c, a.w(0))?))
}

fn a_bounded_camera_algorithm_ctor(c: &mut Cpu) {
    adapt(c, e_bounded_camera_algorithm_ctor)
}

fn e_bounded_camera_algorithm_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(bounded_camera_algorithm_ctor(c, a.w(0))?))
}

/// The replacements of this unit: (address, adapter, name).
/// Vec3_MaxComponent called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_vec3_max_component(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001731c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_vec3_max_component)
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
        let r = vec3_max_component(c, x0);
        set_fret(c, r);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BoundedCameraAlgorithmBase_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bounded_camera_algorithm_base_ctor(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00173208;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bounded_camera_algorithm_base_ctor)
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
        let r = bounded_camera_algorithm_base_ctor(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BoundedCameraAlgorithm_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bounded_camera_algorithm_ctor(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00174190;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bounded_camera_algorithm_ctor)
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
        let r = bounded_camera_algorithm_ctor(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ChaseCameraAlgorithm_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_chase_camera_algorithm_ctor(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00162318;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_chase_camera_algorithm_ctor)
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
        let r = chase_camera_algorithm_ctor(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0016_2318,
        a_chase_camera_algorithm_ctor,
        "ChaseCameraAlgorithm_ctor",
    ),
    (
        0x0017_14e8,
        a_camera_trigger_read_action_type1,
        "CameraTrigger_ReadActionType1",
    ),
    (
        0x0017_15a0,
        a_camera_trigger_read_action_type0,
        "CameraTrigger_ReadActionType0",
    ),
    (
        0x0017_15f8,
        a_camera_trigger_read_action_type2,
        "CameraTrigger_ReadActionType2",
    ),
    (
        0x0017_1680,
        a_camera_trigger_read_action_type3,
        "CameraTrigger_ReadActionType3",
    ),
    (
        0x0017_21c0,
        a_camera_sphere_trigger_get_bounds,
        "CameraSphereTrigger_GetBounds",
    ),
    (
        0x0017_2278,
        a_camera_sphere_trigger_contains_point,
        "CameraSphereTrigger_ContainsPoint",
    ),
    (
        0x0017_2840,
        a_camera_box_trigger_get_bounds,
        "CameraBoxTrigger_GetBounds",
    ),
    (0x0017_31c0, a_vec3_max_component, "Vec3_MaxComponent"),
    (
        0x0017_3208,
        a_bounded_camera_algorithm_base_ctor,
        "BoundedCameraAlgorithmBase_ctor",
    ),
    (
        0x0017_3678,
        a_bounded_camera_algorithm_base_reset,
        "BoundedCameraAlgorithmBase_Reset",
    ),
    (
        0x0017_4190,
        a_bounded_camera_algorithm_ctor,
        "BoundedCameraAlgorithm_ctor",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng};
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 120;
    /// This module's gate word and magic (the real bodies run when the gate is off).
    const GATE: u32 = DATA + 0x4750;
    const MAGIC: u32 = 0x5e32_0006;
    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const FIX: u32 = DATA + 0x174_0000;
    const RES: u32 = FIX;
    const OBJ: u32 = FIX + 0x1000;
    const OUT: u32 = FIX + 0x2000;
    const SRC: u32 = FIX + 0x3000;
    const READER: u32 = FIX + 0x4000;
    const BYTES: u32 = FIX + 0x5000;
    const TRIGGER: u32 = FIX + 0x6000;
    const POINT: u32 = FIX + 0x6100;
    const SELF: u32 = FIX + 0x7000;
    const VT: u32 = FIX + 0x7100;
    const OWNER_WRAP: u32 = FIX + 0x7200;
    const OWNER: u32 = FIX + 0x7300;
    const VT2: u32 = FIX + 0x7400;
    const VEC: u32 = FIX + 0x8000;
    /// The rider whose position is the point (the game's shape), clear of the other objects.
    const RIDER_AT: u32 = FIX + 0x1_0000;

    /// Virtual reset targets: two real guest functions with override slots, faked here.
    const RESET_TARGET_A: u32 = 0x0016_6c60;
    const RESET_TARGET_B: u32 = 0x0016_6550;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn store_v0(c: &mut Cpu, f: fn(&mut Cpu)) {
        f(c);
        let v = c.g[V0][0];
        c.bus.write64(RES, v);
    }

    fn store_f0(c: &mut Cpu, f: fn(&mut Cpu)) {
        f(c);
        let v = c.f[0];
        c.bus.write32(RES, v);
    }

    macro_rules! pair_v0 {
        ($typed:ident, $typed_fn:expr) => {
            fn $typed(c: &mut Cpu) {
                store_v0(c, $typed_fn);
            }
        };
    }

    macro_rules! pair_f0 {
        ($typed:ident, $typed_fn:expr) => {
            fn $typed(c: &mut Cpu) {
                store_f0(c, $typed_fn);
            }
        };
    }

    pair_v0!(chase_ctor_typed, a_chase_camera_algorithm_ctor);
    pair_v0!(type1_typed, a_camera_trigger_read_action_type1);
    pair_v0!(type0_typed, a_camera_trigger_read_action_type0);
    pair_v0!(type2_typed, a_camera_trigger_read_action_type2);
    pair_v0!(type3_typed, a_camera_trigger_read_action_type3);
    pair_v0!(sphere_bounds_typed, a_camera_sphere_trigger_get_bounds);
    pair_v0!(contains_point_typed, a_camera_sphere_trigger_contains_point);
    pair_v0!(box_bounds_typed, a_camera_box_trigger_get_bounds);
    pair_f0!(vec3_max_typed, a_vec3_max_component);
    pair_v0!(base_ctor_typed, a_bounded_camera_algorithm_base_ctor);
    pair_v0!(base_reset_typed, a_bounded_camera_algorithm_base_reset);
    pair_v0!(bounded_ctor_typed, a_bounded_camera_algorithm_ctor);

    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = sx(*v);
        }
    }

    fn pickf(r: &mut Rng, of: &[f32]) -> u32 {
        of[r.next_u32() as usize % of.len()].to_bits()
    }

    /// A moderate float: ordinary values, zeros and signs, occasionally edge bits.
    fn rf(r: &mut Rng) -> u32 {
        if r.next_u32() % 6 == 0 {
            r.edge_f32()
        } else {
            pickf(
                r,
                &[
                    0.0, 0.25, 0.5, 1.0, -1.0, 2.0, -2.0, 5.0, 10.0, 0.125, 3.5, -0.5,
                ],
            )
        }
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), the fakes
    /// gated on, then `fix`.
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

    // --- Fake callees (gated by GATE: the real bodies run when it is off). --------------------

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
            }
        };
    }

    gated_fakes! {
        fake_rider_ctor s01 OVERRIDE_001622B0 f_001622b0__generated |c| answer(c, 0);
        fake_vec_ctor s10 OVERRIDE_0031D5E8 f_0031d5e8__generated |c| answer(c, 0);
        fake_heading_p s02 OVERRIDE_00167D88 f_00167d88__generated |c| answer_f(c, 0x3fc0_0000);
        fake_heading_i s02 OVERRIDE_00167D98 f_00167d98__generated |c| answer_f(c, 0x4020_0000);
        fake_heading_d s02 OVERRIDE_00167DA8 f_00167da8__generated |c| answer_f(c, 0x4040_0000);
        fake_clear_ring s02 OVERRIDE_00167DB8 f_00167db8__generated |c| answer(c, 0);
        fake_sincos s10 OVERRIDE_0031BE50 f_0031be50__generated |c| {
            let x = FpuF32(c.f[12]);
            let sin = x * FpuF32(0x3f00_0000) + FpuF32(0x3e00_0000);
            let cos = x * FpuF32(0x3e80_0000) + FpuF32(0x3f00_0000);
            let sin_at = c.g[A0][0] as u32;
            let cos_at = c.g[A1][0] as u32;
            c.bus.write32(sin_at, sin.0);
            c.bus.write32(cos_at, cos.0);
            answer(c, 0)
        };
        fake_base_ctor s02 OVERRIDE_00173208 f_00173208__generated |c| answer(c, 0);
        fake_reset_a s02 OVERRIDE_00166C60 f_00166c60__generated |c| {
            c.g[V0][0] = 0x1234_5678_9abc_def0u64 ^ c.g[A0][0];
            c.pc = c.g[RA][0] as u32;
        };
        fake_reset_b s02 OVERRIDE_00166550 f_00166550__generated |c| {
            c.g[V0][0] = 0xfedc_ba98_7654_3210u64 ^ c.g[A1][0];
            c.pc = c.g[RA][0] as u32;
        };
    }

    /// The 16-byte vector at `0x4ff130`, the 16-byte zero vector at `0x4ff120`, and the three
    /// gp constants the chase constructor copies.
    fn seed_chase_constants(c: &mut Cpu, r: &mut Rng) {
        for i in 0..4 {
            put32(c, DEFAULT_AXIS + 4 * i, r.next_u32());
            put32(c, ZERO_VEC + 4 * i, r.next_u32());
        }
        put32(c, GAME_GP.wrapping_sub(0x6b08), rf(r));
        put32(c, GAME_GP.wrapping_sub(0x6b04), rf(r));
        put32(c, GAME_GP.wrapping_sub(0x6b00), rf(r));
    }

    /// No branches. Every store (including the five vector constructions, the heading getters,
    /// the ring clear and the `gp` constants) is compared on a garbage object.
    #[test]
    fn chase_camera_algorithm_ctor_boundary() {
        run(chase_ctor_typed, 0x0016_2318, SEEDS, &|c, r, _| {
            for i in 0..(0x3a0 / 4) {
                put32(c, OBJ + 4 * i, r.next_u32());
            }
            seed_chase_constants(c, r);
            args(c, &[OBJ]);
        });
    }

    /// No branches: six word reads, one word read of the second kind and one 3-float vector
    /// read; the real serializer runs and advances the reader's cursor.
    #[test]
    fn camera_trigger_read_action_type1_boundary() {
        run(type1_typed, 0x0017_14e8, SEEDS, &|c, r, _| {
            put32(c, READER, BYTES);
            for i in 0..0x40 {
                put32(c, BYTES + 4 * i, r.next_u32());
            }
            for i in 0..0x10 {
                put32(c, OUT + 4 * i, r.next_u32());
            }
            args(c, &[READER, OUT]);
        });
    }

    /// No branches: the two reads of different kinds, their sum and the type word.
    #[test]
    fn camera_trigger_read_action_type0_boundary() {
        run(type0_typed, 0x0017_15a0, SEEDS, &|c, r, _| {
            put32(c, READER, BYTES);
            for i in 0..0x40 {
                put32(c, BYTES + 4 * i, r.next_u32());
            }
            for i in 0..0x10 {
                put32(c, OUT + 4 * i, r.next_u32());
            }
            args(c, &[READER, OUT]);
        });
    }

    /// No branches: five word reads and the type word.
    #[test]
    fn camera_trigger_read_action_type2_boundary() {
        run(type2_typed, 0x0017_15f8, SEEDS, &|c, r, _| {
            put32(c, READER, BYTES);
            for i in 0..0x40 {
                put32(c, BYTES + 4 * i, r.next_u32());
            }
            for i in 0..0x10 {
                put32(c, OUT + 4 * i, r.next_u32());
            }
            args(c, &[READER, OUT]);
        });
    }

    /// Leaf, no branches: the type word 3 and return 0.
    #[test]
    fn camera_trigger_read_action_type3_boundary() {
        run(type3_typed, 0x0017_1680, SEEDS, &|c, _, _| {
            for i in 0..0x10 {
                put32(c, OUT + 4 * i, 0x1234_5678 ^ i);
            }
            args(c, &[0, OUT]);
        });
    }

    /// Sphere bounds: no branches; the real `Vec3_MaxComponent` runs on the scale triple, the
    /// centre and radius are random (including edge values), and the output is garbage before.
    #[test]
    fn camera_sphere_trigger_get_bounds_boundary() {
        run(sphere_bounds_typed, 0x0017_21c0, SEEDS, &|c, r, _| {
            for off in [0u32, 4, 8, TRIGGER_SCALE, TRIGGER_SCALE_Y, TRIGGER_SCALE_Z] {
                put32(c, SRC + off, rf(r));
            }
            for i in 0..8 {
                put32(c, OUT + 4 * i, r.next_u32());
            }
            args(c, &[OUT, SRC]);
        });
    }

    /// Box bounds: same body as the sphere bounds, against the box twin and adapter.
    #[test]
    fn camera_box_trigger_get_bounds_boundary() {
        run(box_bounds_typed, 0x0017_2840, SEEDS, &|c, r, _| {
            for off in [0u32, 4, 8, TRIGGER_SCALE, TRIGGER_SCALE_Y, TRIGGER_SCALE_Z] {
                put32(c, SRC + off, rf(r));
            }
            for i in 0..8 {
                put32(c, OUT + 4 * i, r.next_u32());
            }
            args(c, &[OUT, SRC]);
        });
    }

    /// The value core on its own: its eight words stored as the adapter lays them out (min quad
    /// at `out`, max quad at `out + 0x10`) leave the adapter's RAM, calls and result.
    fn bounds_core_typed(c: &mut Cpu) {
        let ra = c.g[RA][0];
        let (out, src) = (arg(c, 0), arg(c, 1));
        let r = camera_trigger_get_bounds_value(c, src).map(|b| {
            for i in 0..4u32 {
                put32(c, out + 4 * i, b[i as usize]);
                put32(c, out + 0x10 + 4 * i, b[4 + i as usize]);
            }
            out
        });
        done(c, ra, r);
        let v = c.g[V0][0];
        c.bus.write64(RES, v);
    }

    /// `camera_trigger_get_bounds_value` against the adapter (the generated sphere body).
    #[test]
    fn camera_trigger_get_bounds_value_boundary() {
        run(bounds_core_typed, 0x0017_21c0, SEEDS, &|c, r, _| {
            for off in [0u32, 4, 8, TRIGGER_SCALE, TRIGGER_SCALE_Y, TRIGGER_SCALE_Z] {
                put32(c, SRC + off, rf(r));
            }
            for i in 0..8 {
                put32(c, OUT + 4 * i, r.next_u32());
            }
            args(c, &[OUT, SRC]);
        });
    }

    /// Both outcomes of the final `<= 1` compare: the probe is either a small offset from the
    /// trigger position (inside) or a far offset (outside); the three rotations, translation
    /// row and fake `Math_SinCos` call arguments (`f12`, stale `f13`, pointers) are compared.
    #[test]
    fn camera_sphere_trigger_contains_point_boundary() {
        run(contains_point_typed, 0x0017_2278, SEEDS, &|c, r, seed| {
            // The identity matrix and the three axes (ordinary non-degenerate values).
            for i in 0..16 {
                put32(c, IDENTITY_MTX + 4 * i, r.f32(1.0));
            }
            for off in [AXIS_X, AXIS_Y, AXIS_Z] {
                put32(c, off, r.f32(1.0));
                put32(c, off + 4, r.f32(1.0));
                put32(c, off + 8, r.f32(1.0));
            }
            let px = r.f32(5.0);
            let py = r.f32(5.0);
            let pz = r.f32(5.0);
            put32(c, TRIGGER + TRIGGER_POS, px);
            put32(c, TRIGGER + TRIGGER_POS + 4, py);
            put32(c, TRIGGER + TRIGGER_POS + 8, pz);
            put32(
                c,
                TRIGGER + TRIGGER_ANGLE_0,
                pickf(r, &[0.0, 0.25, -0.5, 1.0, -1.5]),
            );
            put32(
                c,
                TRIGGER + TRIGGER_ANGLE_1,
                pickf(r, &[0.0, 0.5, -0.25, 1.5, -1.0]),
            );
            put32(
                c,
                TRIGGER + TRIGGER_ANGLE_2,
                pickf(r, &[0.0, -0.5, 0.75, -1.25, 2.0]),
            );
            put32(c, TRIGGER + TRIGGER_SCALE, pickf(r, &[0.5, 1.0, 2.0]));
            put32(c, TRIGGER + TRIGGER_SCALE_Y, pickf(r, &[0.5, 1.0, 2.0]));
            put32(c, TRIGGER + TRIGGER_SCALE_Z, pickf(r, &[0.5, 1.0, 2.0]));
            // Inside / outside the unit sphere: a small or large offset from the position.
            let d: f32 = if seed % 2 == 0 { 0.001 } else { 100.0 };
            c.f[12] = r.next_u32();
            c.f[13] = r.next_u32();
            // Half the seeds take the game's shape: the point is a typed rider's position,
            // adopted with wrong bytes behind it.
            let typed = seed / 2 % 2 == 1;
            let point = if typed {
                RIDER_AT + RIDER_POSITION
            } else {
                POINT
            };
            put32(c, point, (f32::from_bits(px) + d).to_bits());
            put32(c, point + 4, (f32::from_bits(py) - d).to_bits());
            put32(c, point + 8, (f32::from_bits(pz) + d).to_bits());
            put32(c, point + 0xc, 1.0f32.to_bits());
            args(c, &[TRIGGER, point]);
            if typed {
                crate::difftest::adopt_stale::<Rider>(c, RIDER_AT);
            }
        });
    }

    /// All four branches of the max comparisons: `y < x` with `z < x` / `z >= x` and `y >= x`
    /// with `z < y` / `z >= y`, seeded deterministically by `seed % 4` plus random values.
    #[test]
    fn vec3_max_component_boundary() {
        run(vec3_max_typed, 0x0017_31c0, SEEDS, &|c, r, seed| {
            let (x, y, z) = match seed % 4 {
                0 => (1.0f32, 0.0f32, 0.5f32),
                1 => (1.0f32, 0.0f32, 2.0f32),
                2 => (0.0f32, 1.0f32, 0.5f32),
                _ => (0.0f32, 1.0f32, 2.0f32),
            };
            let (x, y, z) = if seed % 8 >= 4 {
                (
                    f32::from_bits(rf(r)),
                    f32::from_bits(rf(r)),
                    f32::from_bits(rf(r)),
                )
            } else {
                (x, y, z)
            };
            put32(c, VEC, x.to_bits());
            put32(c, VEC + 4, y.to_bits());
            put32(c, VEC + 8, z.to_bits());
            args(c, &[VEC]);
        });
    }

    /// No branches: the rider-camera constructor call and every field of the base object,
    /// with the three `gp` constants and the `0x4ff130` quad randomised.
    #[test]
    fn bounded_camera_algorithm_base_ctor_boundary() {
        run(base_ctor_typed, 0x0017_3208, SEEDS, &|c, r, _| {
            for i in 0..(0x84 / 4) {
                put32(c, OBJ + 4 * i, r.next_u32());
            }
            for off in [0x6434u32, 0x6430, 0x642c] {
                put32(c, GAME_GP.wrapping_sub(off), rf(r));
            }
            for i in 0..4 {
                put32(c, DEFAULT_AXIS + 4 * i, r.next_u32());
            }
            args(c, &[OBJ]);
        });
    }

    /// No branches: both virtual calls, with negative/positive `i16` `this` deltas, a 64-bit
    /// first result forwarded whole in `a1`, and a 64-bit second result returned whole.
    #[test]
    fn bounded_camera_algorithm_base_reset_boundary() {
        run(base_reset_typed, 0x0017_3678, SEEDS, &|c, r, _| {
            for i in 0..0x40 {
                put32(c, SELF + 4 * i, r.next_u32());
            }
            put32(c, SELF + OBJ_VTABLE, VT);
            put32(c, SELF + OBJ_OWNER, OWNER_WRAP);
            put32(c, OWNER_WRAP + OWNER_OBJ, OWNER);
            put32(c, OWNER + OWNER_BOUND, VT2);
            let d1 = (r.next_u32() as i16 & !3) as u16 as u32;
            let d2 = (r.next_u32() as i16 & !3) as u16 as u32;
            c.bus.write16(VT + VT_SELF_RESET, d1 as u16);
            put32(c, VT + VT_SELF_RESET_FN, RESET_TARGET_B);
            c.bus.write16(VT2 + VT_BOUND_GET, d2 as u16);
            put32(c, VT2 + VT_BOUND_GET_FN, RESET_TARGET_A);
            args(c, &[SELF]);
        });
    }

    /// No branches: the base constructor call, tag 0x5b, vtable `D_0045C458`, and the two
    /// cleared link words on a garbage object.
    #[test]
    fn bounded_camera_algorithm_ctor_boundary() {
        run(bounded_ctor_typed, 0x0017_4190, SEEDS, &|c, r, _| {
            for i in 0..(0x84 / 4) {
                put32(c, OBJ + 4 * i, r.next_u32());
            }
            args(c, &[OBJ]);
        });
    }
}
