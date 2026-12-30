//! `src/camera/camera.cpp`, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-camera-camera-5`): the chase camera algorithms' deleting destructors, the camera
//! controller's script-camera exit, the chase camera's one-time static set-up, the matrix chase
//! camera's update and the spline camera's constructor and update.
//!
//! The algorithms and the controller stay in guest RAM where the register-level code still reads
//! them, through named offsets. Calls into code that is still register-level (the chase
//! destructor and constructor, the controller's algorithm switch, the rider state gatherer, the
//! spline library, the maths library, the owner rig's virtual methods) stay `gcall`s by address,
//! so the call logs match the old bodies'; the float arguments of those calls (`f12`..`f19`) are
//! set where the old body set them and left alone where it did not (the boundary oracle compares
//! `f12` and `f13` at every call).
//!
//! Floats: FPU arithmetic goes through [`FpuF32`] in the old operation order, the VU0 macro code
//! (vector add, subtract, scale by a register, the four-lane length, the cross product) through
//! [`VuF32`] lane by lane in the old instruction order. The vector scratch of the old bodies is a
//! Rust value, except where a register-level callee reads or fills it through a pointer (the
//! gathered rider state and the owner rig's outputs): those are lent guest memory
//! (`scratch::lend`), read back at once.
//!
//! The one-time static set-up is a data table (the colour, flag and index records the game
//! initialises at boot): the stores are kept in the old order, the values that come from the
//! constant pool are read from guest memory when stored.
//!
//! Not reproduced on purpose: cycle charges, event delivery, stack frames (only the lent buffers
//! above), VU0 register and accumulator leftovers, FCC leftovers, the register arguments the old
//! bodies left set for callees that do not read them (the shake presets' filler registers, the
//! stale `a1`..`a3` of the spline library calls) and the scratch values left in registers.

use crate::abi::{arg, farg, set_ret};
use crate::call::{Unwound, gcall};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::{read_chase, with_chase};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

/// `GameCamera_InitShakePresets()`.
const INIT_SHAKE_PRESETS: u32 = 0x0015_e2a8;
/// `ChaseCameraAlgorithm_GatherRiderState(this, info, eight tuning floats in f12..f19)`.
const GATHER_RIDER_STATE: u32 = 0x0016_2568;
/// `Math_Cos(x)` / `Math_Sin(x)` (`f12` in, `f0` out).
const MATH_COS: u32 = 0x0031_c040;
const MATH_SIN: u32 = 0x0031_bf60;
/// `cCSICubicSpline_ctor(spline)`, `_Init(spline, 4)`, `_AddPoint(spline)` (`f12` time, `f13`
/// value), `_Evaluate(spline)` (`f12` in, `f0` out).
const SPLINE_CTOR: u32 = 0x0031_d5e8;

// --- Guest data. -------------------------------------------------------------------------------

/// The value of `gp` the game runs with (globals are addressed relative to it).
const GP_BASE: u32 = 0x004a_30f0;
/// World up (`0x4ff160`) and the side axis next to it (`0x4ff140`).
const WORLD_UP: u32 = 0x004f_f160;
const WORLD_SIDE: u32 = 0x004f_f140;
/// The vtable words of the camera classes: `0x460000` minus the offset of the vtable inside the
/// image.
const VTABLE_BASE: u32 = 0x0046_0000;

/// The chase algorithm's vtable (`+0x10`); its other fields (focus `target_pos`, owner rig
/// `target`, eye `position`) are `ChaseAlgorithm` fields.
const CA_VTABLE: u32 = 0x10;
/// The rig's virtual methods, as byte offsets into its vtable (`{ short delta; short; fn }`): the
/// focus point (slot 1) and the forward direction (slot 4); both write a quad through a hidden
/// first argument.
const RIG_FOCUS: u32 = 0x8;
const RIG_FORWARD: u32 = 0x20;
/// The gathered rider state: its direction quad.
const INFO_DIRECTION: u32 = 0x20;

/// The matrix chase algorithm's orbit angle.
const MC_ANGLE: u32 = 0x390;

/// The spline camera: the three splines (x, y, z; 0xc bytes each), the
/// path length in time (`+0x3b4`), the time along the path (`+0x3b8`), the speed (`+0x3bc`), the
/// lead along the forward direction (`+0x3c0`) and the height above the focus (`+0x3c4`).
const SC_SPLINE_X: u32 = 0x390;
const SC_SPLINE_Y: u32 = 0x39c;
const SC_SPLINE_Z: u32 = 0x3a8;
const SC_END: u32 = 0x3b4;
const SC_TIME: u32 = 0x3b8;
const SC_SPEED: u32 = 0x3bc;
const SC_LEAD: u32 = 0x3c0;
const SC_HEIGHT: u32 = 0x3c4;

/// The controller: the algorithm to fall back to (`+0x24`), the mode flags (`+0x30`: bits 0 and 1
/// script camera, bit 2 fixed) and the argument of the switch (`+0x34`).
const CC_DEFAULT: u32 = 0x24;
const CC_FLAGS: u32 = 0x30;
const CC_ARGUMENT: u32 = 0x34;
/// The fixed algorithm of the controller (`0x42`).
const ALGORITHM_FIXED: u32 = 0x42;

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

/// `vadd.xyzw` / `vsub.xyzw`.
fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

/// `vmulx.xyzw`: every lane times a scalar (broadcast from `vf3.x`).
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

/// A maths library call with the argument in `f12` and the result in `f0`.
fn math(c: &mut Cpu, f: u32, x: FpuF32) -> R<FpuF32> {
    c.f[12] = x.0;
    gcall(c, f, NO_ARGS)?;
    Ok(FpuF32(c.f[0]))
}

/// A rig method of the shape `fn(out, rig + delta)`: slot at byte offset `vt_off` of the rig's
/// vtable (`{ short delta; short; fn }`). The method fills `out`, a lent quadword; returns it.
fn rig_quad(c: &mut Cpu, rig: u32, vt_off: u32) -> R<V4> {
    let vt = rd32(c, rig);
    let delta = c.lh(vt.wrapping_add(vt_off)) as u32;
    let f = rd32(c, vt.wrapping_add(vt_off + 4));
    lend(c, 0x10, |c, out| -> R<V4> {
        gcall(c, f, [out, rig.wrapping_add(delta)])?;
        Ok(rdq(c, out))
    })
}

/// `cCSICubicSpline_Evaluate(spline, t)`.
fn spline_eval(c: &mut Cpu, spline: u32, t: FpuF32) -> R<FpuF32> {
    ssx3_game_bx::cubicspline::call_c_csi_cubic_spline_evaluate(c, spline, t.0)?;
    Ok(FpuF32(c.f[0]))
}

/// The point of the three splines at `t` (x, y, z, and w = 1).
fn spline_point(c: &mut Cpu, this: u32, t: FpuF32) -> R<V4> {
    let x = spline_eval(c, this + SC_SPLINE_X, t)?;
    let y = spline_eval(c, this + SC_SPLINE_Y, t)?;
    let z = spline_eval(c, this + SC_SPLINE_Z, t)?;
    Ok([vu(x), vu(y), vu(z), VuF32::ONE])
}

// --- The deleting destructors. -----------------------------------------------------------------

/// A chase-camera destructor that chains to the base destructor (`ChaseCameraAlgorithm_dtor`,
/// with the same flags) after storing its own vtable at `this + 0x10`.
fn chained_chase_dtor(c: &mut Cpu, this: u32, flags: u32, vtable: u32) -> R<()> {
    wr32(c, this + CA_VTABLE, vtable);
    crate::camera::call_chase_camera_algorithm_dtor(c, this, flags)?;
    Ok(())
}

/// `MatrixChaseCameraAlgorithm::~MatrixChaseCameraAlgorithm(this, flags)` (0x1607a0).
pub fn matrix_chase_camera_algorithm_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    chained_chase_dtor(c, this, flags, VTABLE_BASE - 0x45a8)
}

/// `RelativeChaseCameraAlgorithm::~RelativeChaseCameraAlgorithm(this, flags)` (0x160bb8).
pub fn relative_chase_camera_algorithm_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    chained_chase_dtor(c, this, flags, VTABLE_BASE - 0x4620)
}

/// `IdleChaseCameraAlgorithm::~IdleChaseCameraAlgorithm(this, flags)` (0x1616e8).
pub fn idle_chase_camera_algorithm_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    chained_chase_dtor(c, this, flags, VTABLE_BASE - 0x44b8)
}

/// `LazyChaseCameraAlgorithm::~LazyChaseCameraAlgorithm(this, flags)` (0x1682f8).
pub fn lazy_chase_camera_algorithm_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    chained_chase_dtor(c, this, flags, VTABLE_BASE - 0x39d8)
}

/// `LookBackChaseCameraAlgorithm::~LookBackChaseCameraAlgorithm(this, flags)` (0x168690).
pub fn look_back_chase_camera_algorithm_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    chained_chase_dtor(c, this, flags, VTABLE_BASE - 0x3960)
}

/// `MidRightChaseCameraAlgorithm::~MidRightChaseCameraAlgorithm(this, flags)` (0x168a08).
pub fn mid_right_chase_camera_algorithm_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    chained_chase_dtor(c, this, flags, VTABLE_BASE - 0x3ac8)
}

/// `MidLeftChaseCameraAlgorithm::~MidLeftChaseCameraAlgorithm(this, flags)` (0x168d18).
pub fn mid_left_chase_camera_algorithm_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    chained_chase_dtor(c, this, flags, VTABLE_BASE - 0x3a50)
}

/// A deleting destructor: the vtable goes to `this + field`, then `operator delete(this)` (the
/// old body leaves `flags & 1` = 1 in `a1`) when bit 0 of `flags` is set.
fn deleting_dtor(c: &mut Cpu, this: u32, flags: u32, vtable: u32, field: u32) -> R<()> {
    wr32(c, this + field, vtable);
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

/// `CameraAlgorithm::~CameraAlgorithm(this, flags)` (0x167de8).
pub fn camera_algorithm_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    deleting_dtor(c, this, flags, VTABLE_BASE - 0x4220, CA_VTABLE)
}

/// `ManualCamAlgoBase::~ManualCamAlgoBase(this, flags)` (0x167ea0).
pub fn manual_cam_algo_base_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    deleting_dtor(c, this, flags, VTABLE_BASE - 0x4220, CA_VTABLE)
}

/// `ManualCamAlgo::~ManualCamAlgo(this, flags)` (0x167f10).
pub fn manual_cam_algo_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    deleting_dtor(c, this, flags, VTABLE_BASE - 0x4220, CA_VTABLE)
}

/// `EditorCamAlgo::~EditorCamAlgo(this, flags)` (0x167f40).
pub fn editor_cam_algo_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    deleting_dtor(c, this, flags, VTABLE_BASE - 0x4220, CA_VTABLE)
}

/// `RiderCameraAlgorithm::~RiderCameraAlgorithm(this, flags)` (0x167f70).
pub fn rider_camera_algorithm_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    deleting_dtor(c, this, flags, VTABLE_BASE - 0x4220, CA_VTABLE)
}

/// `CameraBase::~CameraBase(this, flags)` (0x168030): the vtable goes to `+0x90` (the base's own
/// slot).
pub fn camera_base_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    deleting_dtor(c, this, flags, VTABLE_BASE - 0x4750, 0x90)
}

// --- The controller. ---------------------------------------------------------------------------

/// `void ChaseCamController_RestoreDefaultAlgorithm(Ctrl* this)` (0x162290): switch back to the
/// algorithm stored at `+0x24`, immediately.
pub fn chase_cam_controller_restore_default_algorithm(c: &mut Cpu, this: u32) -> R<()> {
    let algorithm = rd32(c, this + CC_DEFAULT);
    crate::cameracontroller::call_chase_cam_controller_set_algorithm_immediate(
        c, this, algorithm, 0,
    )?;
    Ok(())
}

/// `void ChaseCamController_EndScriptCamera(Ctrl* this)` (0x161f50): clear the script-camera
/// bits (0 and 1) of the flag word at `+0x30`; unless bit 2 was set, switch to the algorithm at
/// `+0x24`, otherwise to the fixed one (`0x42`). The switch's argument comes from `+0x34`.
pub fn chase_cam_controller_end_script_camera(c: &mut Cpu, this: u32) -> R<()> {
    let flags = rd32(c, this + CC_FLAGS);
    wr32(c, this + CC_FLAGS, flags & !3);
    let algorithm = if flags & 4 == 0 {
        rd32(c, this + CC_DEFAULT)
    } else {
        ALGORITHM_FIXED
    };
    let argument = rd32(c, this + CC_ARGUMENT);
    crate::cameracontroller::call_chase_cam_controller_set_algorithm_immediate(
        c, this, algorithm, argument,
    )?;
    Ok(())
}

// --- The static set-up. ------------------------------------------------------------------------

/// Where a boot-time store goes: an absolute address, or `gp + offset`.
#[derive(Clone, Copy)]
enum Dest {
    Abs(u32),
    Gp(i32),
}

/// What it stores: literal bits, or the constant-pool word at `gp + offset`.
#[derive(Clone, Copy)]
enum Value {
    Bits(u32),
    Pool(i32),
}

/// How wide: a word (`sw` / `swc1`) or a byte (`sb`).
#[derive(Clone, Copy)]
enum Width {
    Word,
    Byte,
}

use Dest::{Abs, Gp};
use Value::{Bits, Pool};
use Width::{Byte, Word};
use ssx3_game_base::icall::{Args, Done, Out, adapt};

fn run_stores(c: &mut Cpu, table: &[(Dest, Value, Width)]) {
    for &(dest, value, width) in table {
        let v = match value {
            Bits(bits) => bits,
            Pool(off) => rd32(c, GP_BASE.wrapping_add(off as u32)),
        };
        let at = match dest {
            Abs(a) => a,
            Gp(off) => GP_BASE.wrapping_add(off as u32),
        };
        match width {
            Word => wr32(c, at, v),
            Byte => c.sb(at, v as u64),
        }
    }
}

/// `void ChaseCameraAlgorithm_StaticInit(int initialize, int priority)` (0x1673f8): the chase
/// camera's one-time static init. It does its work only for `priority == 0xffff` and a non-zero
/// `initialize`: fills the camera colour table at `0x4c5020`, the flag records at `gp + 0x1c50`,
/// the axis-flip matrix, calls `GameCamera_InitShakePresets` (`f12` and `f13` as the old body
/// left them), then writes the byte and word fields at `gp + 0x1cd0..` and the three
/// `persistentPlayerChoiceType` words (61).
pub fn chase_camera_algorithm_static_init(c: &mut Cpu, initialize: u32, priority: u32) -> R<()> {
    if priority != 0xffff || initialize == 0 {
        return Ok(());
    }
    run_stores(c, PRE);
    c.f[12] = rd32(c, GP_BASE.wrapping_sub(0x67f0));
    c.f[13] = rd32(c, GP_BASE.wrapping_sub(0x686c));
    gcall(c, INIT_SHAKE_PRESETS, NO_ARGS)?;
    run_stores(c, POST);
    Ok(())
}

/// `void ChaseCameraAlgorithm_GlobalCtors(void)` (0x168298): the one-time static set-up with
/// `initialize = 1`, `priority = 0xffff`.
pub fn chase_camera_algorithm_global_ctors(c: &mut Cpu) -> R<()> {
    call_chase_camera_algorithm_static_init(c, 1, 0xffff)?;
    Ok(())
}

const PRE: &[(Dest, Value, Width)] = &[
    (Abs(0x004c5030), Pool(-0x689c), Word),
    (Abs(0x004c5040), Pool(-0x6898), Word),
    (Abs(0x004c5050), Pool(-0x6894), Word),
    (Abs(0x004c505c), Pool(-0x6890), Word),
    (Abs(0x004c5060), Pool(-0x688c), Word),
    (Abs(0x004c5070), Pool(-0x6888), Word),
    (Abs(0x004c5080), Pool(-0x6884), Word),
    (Abs(0x004c508c), Pool(-0x6880), Word),
    (Abs(0x004c5090), Pool(-0x687c), Word),
    (Abs(0x004c50a0), Pool(-0x6878), Word),
    (Abs(0x004c5020), Bits(0x3f800000), Word),
    (Abs(0x004c502c), Bits(0x3f000000), Word),
    (Abs(0x004c504c), Bits(0x0), Word),
    (Abs(0x004c5054), Pool(-0x6874), Word),
    (Abs(0x004c5058), Pool(-0x6870), Word),
    (Abs(0x004c5064), Pool(-0x686c), Word),
    (Abs(0x004c5068), Pool(-0x6868), Word),
    (Abs(0x004c506c), Bits(0x0), Word),
    (Abs(0x004c507c), Bits(0x0), Word),
    (Abs(0x004c5084), Pool(-0x6864), Word),
    (Abs(0x004c5088), Pool(-0x6860), Word),
    (Abs(0x004c5094), Pool(-0x685c), Word),
    (Abs(0x004c509c), Bits(0x3f800000), Word),
    (Abs(0x004c5024), Bits(0x3f800000), Word),
    (Abs(0x004c5028), Bits(0x3f800000), Word),
    (Abs(0x004c5034), Bits(0x3f800000), Word),
    (Abs(0x004c5038), Bits(0x3f800000), Word),
    (Abs(0x004c503c), Bits(0x0), Word),
    (Abs(0x004c5044), Bits(0x3f800000), Word),
    (Abs(0x004c5048), Bits(0x3f800000), Word),
    (Abs(0x004c5074), Bits(0x3f800000), Word),
    (Abs(0x004c5078), Bits(0x3f800000), Word),
    (Abs(0x004c5098), Bits(0x3f800000), Word),
    (Abs(0x004c50a4), Pool(-0x6858), Word),
    (Abs(0x004c50b0), Pool(-0x6854), Word),
    (Abs(0x004c50bc), Pool(-0x6850), Word),
    (Abs(0x004c50ec), Pool(-0x684c), Word),
    (Abs(0x004c50a8), Pool(-0x6848), Word),
    (Abs(0x004c50ac), Bits(0x0), Word),
    (Abs(0x004c50b4), Pool(-0x6844), Word),
    (Abs(0x004c50b8), Pool(-0x6840), Word),
    (Abs(0x004c50c0), Bits(0x3f800000), Word),
    (Abs(0x004c50cc), Bits(0x3f800000), Word),
    (Abs(0x004c50d0), Bits(0x3f800000), Word),
    (Abs(0x004c50dc), Bits(0x0), Word),
    (Abs(0x004c50e0), Bits(0x3f800000), Word),
    (Abs(0x004c50e8), Pool(-0x683c), Word),
    (Abs(0x004c50f0), Bits(0x3f800000), Word),
    (Abs(0x004c50fc), Bits(0x3f800000), Word),
    (Abs(0x004c5100), Bits(0x3f800000), Word),
    (Abs(0x004c510c), Bits(0x3f800000), Word),
    (Abs(0x004c5110), Bits(0x3f800000), Word),
    (Abs(0x004c511c), Bits(0x0), Word),
    (Abs(0x004c5120), Bits(0x3f800000), Word),
    (Abs(0x004c50c4), Bits(0x3f800000), Word),
    (Abs(0x004c50c8), Bits(0x3f800000), Word),
    (Abs(0x004c50d4), Bits(0x0), Word),
    (Abs(0x004c50d8), Bits(0x0), Word),
    (Abs(0x004c50e4), Pool(-0x684c), Word),
    (Abs(0x004c50f4), Bits(0x3f800000), Word),
    (Abs(0x004c50f8), Bits(0x3f800000), Word),
    (Abs(0x004c5104), Bits(0x3f800000), Word),
    (Abs(0x004c5108), Bits(0x3f800000), Word),
    (Abs(0x004c5114), Bits(0x0), Word),
    (Abs(0x004c5118), Bits(0x0), Word),
    (Abs(0x004c5124), Bits(0x0), Word),
    (Abs(0x004c5128), Bits(0x0), Word),
    (Abs(0x004c512c), Bits(0x0), Word),
    (Abs(0x004c516c), Bits(0x3f000000), Word),
    (Abs(0x004c517c), Pool(-0x6838), Word),
    (Abs(0x004c5190), Pool(-0x6834), Word),
    (Abs(0x004c5130), Bits(0x3f800000), Word),
    (Abs(0x004c513c), Bits(0x3f800000), Word),
    (Abs(0x004c5140), Bits(0x3f800000), Word),
    (Abs(0x004c514c), Bits(0x3f000000), Word),
    (Abs(0x004c5150), Bits(0x3f800000), Word),
    (Abs(0x004c515c), Bits(0x3f000000), Word),
    (Abs(0x004c5160), Bits(0x3f800000), Word),
    (Abs(0x004c5170), Bits(0x3f800000), Word),
    (Abs(0x004c5174), Pool(-0x6830), Word),
    (Abs(0x004c5178), Pool(-0x682c), Word),
    (Abs(0x004c5180), Bits(0x3f800000), Word),
    (Abs(0x004c5188), Pool(-0x6828), Word),
    (Abs(0x004c518c), Bits(0x0), Word),
    (Abs(0x004c5194), Pool(-0x6824), Word),
    (Abs(0x004c5198), Pool(-0x6820), Word),
    (Abs(0x004c519c), Bits(0x0), Word),
    (Abs(0x004c51a0), Bits(0x3f800000), Word),
    (Abs(0x004c51ac), Bits(0x3f800000), Word),
    (Abs(0x004c51b0), Bits(0x3f800000), Word),
    (Abs(0x004c5134), Bits(0x3f800000), Word),
    (Abs(0x004c5138), Bits(0x3f800000), Word),
    (Abs(0x004c5144), Bits(0x3f000000), Word),
    (Abs(0x004c5148), Bits(0x3f800000), Word),
    (Abs(0x004c5154), Bits(0x3f000000), Word),
    (Abs(0x004c5158), Bits(0x3f800000), Word),
    (Abs(0x004c5164), Bits(0x3f000000), Word),
    (Abs(0x004c5168), Bits(0x3f800000), Word),
    (Abs(0x004c5184), Bits(0x3f800000), Word),
    (Abs(0x004c51a4), Bits(0x3f800000), Word),
    (Abs(0x004c51a8), Bits(0x3f800000), Word),
    (Abs(0x004c51b4), Bits(0x3f800000), Word),
    (Abs(0x004c51dc), Pool(-0x681c), Word),
    (Abs(0x004c51fc), Pool(-0x6818), Word),
    (Abs(0x004c51b8), Pool(-0x6814), Word),
    (Abs(0x004c51bc), Bits(0x0), Word),
    (Abs(0x004c51c0), Bits(0x3f800000), Word),
    (Abs(0x004c51c8), Pool(-0x680c), Word),
    (Abs(0x004c51c4), Pool(-0x6810), Word),
    (Abs(0x004c51cc), Bits(0x0), Word),
    (Abs(0x004c51d0), Bits(0x3f800000), Word),
    (Abs(0x004c51d4), Pool(-0x6808), Word),
    (Abs(0x004c51d8), Pool(-0x6804), Word),
    (Abs(0x004c51e0), Bits(0x3f800000), Word),
    (Abs(0x004c51e8), Pool(-0x6800), Word),
    (Abs(0x004c51ec), Bits(0x3f800000), Word),
    (Abs(0x004c51f0), Bits(0x3f800000), Word),
    (Abs(0x004c51f4), Pool(-0x67fc), Word),
    (Abs(0x004c5200), Bits(0x3f800000), Word),
    (Abs(0x004c520c), Bits(0x3f800000), Word),
    (Abs(0x004c5210), Bits(0x3f800000), Word),
    (Abs(0x004c521c), Bits(0x3f800000), Word),
    (Abs(0x004c5220), Bits(0x3f800000), Word),
    (Abs(0x004c5224), Pool(-0x67f8), Word),
    (Abs(0x004c5228), Pool(-0x67f4), Word),
    (Abs(0x004c522c), Bits(0x0), Word),
    (Abs(0x004c5230), Bits(0x3f800000), Word),
    (Abs(0x004c51e4), Pool(-0x67f0), Word),
    (Abs(0x004c51f8), Bits(0x3f800000), Word),
    (Abs(0x004c5204), Bits(0x3f800000), Word),
    (Abs(0x004c5208), Bits(0x3f800000), Word),
    (Abs(0x004c5214), Bits(0x3f800000), Word),
    (Abs(0x004c5218), Bits(0x3f800000), Word),
    (Abs(0x004c5234), Bits(0x3f800000), Word),
    (Abs(0x004c5238), Bits(0x3f800000), Word),
    (Abs(0x004c523c), Bits(0x3f800000), Word),
    (Abs(0x004c5270), Pool(-0x67ec), Word),
    (Abs(0x004c528c), Pool(-0x67e8), Word),
    (Abs(0x004c529c), Pool(-0x67e4), Word),
    (Abs(0x004c52bc), Pool(-0x67e0), Word),
    (Abs(0x004c5240), Bits(0x3f800000), Word),
    (Abs(0x004c5244), Pool(-0x67dc), Word),
    (Abs(0x004c524c), Bits(0x0), Word),
    (Abs(0x004c5250), Bits(0x3f800000), Word),
    (Abs(0x004c525c), Bits(0x3f800000), Word),
    (Abs(0x004c5260), Bits(0x3f800000), Word),
    (Abs(0x004c526c), Bits(0x0), Word),
    (Abs(0x004c527c), Bits(0x0), Word),
    (Abs(0x004c5280), Bits(0x3f800000), Word),
    (Abs(0x004c5284), Pool(-0x67d8), Word),
    (Abs(0x004c5288), Pool(-0x67d4), Word),
    (Abs(0x004c5290), Bits(0x3f800000), Word),
    (Abs(0x004c5294), Pool(-0x67d0), Word),
    (Abs(0x004c52a0), Bits(0x3f800000), Word),
    (Abs(0x004c52a8), Pool(-0x67cc), Word),
    (Abs(0x004c52ac), Bits(0x0), Word),
    (Abs(0x004c52b0), Bits(0x3f800000), Word),
    (Abs(0x004c52b4), Pool(-0x67c8), Word),
    (Abs(0x004c52c0), Bits(0x3f800000), Word),
    (Abs(0x004c5248), Bits(0x3f800000), Word),
    (Abs(0x004c5254), Bits(0x3f800000), Word),
    (Abs(0x004c5258), Bits(0x3f800000), Word),
    (Abs(0x004c5264), Bits(0x3f800000), Word),
    (Abs(0x004c5268), Bits(0x0), Word),
    (Abs(0x004c5274), Bits(0x0), Word),
    (Abs(0x004c5278), Bits(0x0), Word),
    (Abs(0x004c5298), Bits(0x3f800000), Word),
    (Abs(0x004c52a4), Bits(0x3f800000), Word),
    (Abs(0x004c52b8), Bits(0x3f800000), Word),
    (Abs(0x004c52c4), Bits(0x3f800000), Word),
    (Abs(0x004c52dc), Pool(-0x67f0), Word),
    (Abs(0x004c531c), Pool(-0x67c4), Word),
    (Abs(0x004c532c), Pool(-0x67c0), Word),
    (Abs(0x004c52cc), Bits(0x3f800000), Word),
    (Abs(0x004c52d0), Bits(0x3f800000), Word),
    (Abs(0x004c52e0), Bits(0x3f800000), Word),
    (Abs(0x004c52ec), Bits(0x0), Word),
    (Abs(0x004c52f0), Bits(0x3f800000), Word),
    (Abs(0x004c52fc), Bits(0x0), Word),
    (Abs(0x004c5300), Bits(0x3f800000), Word),
    (Abs(0x004c530c), Bits(0x0), Word),
    (Abs(0x004c5310), Bits(0x3f800000), Word),
    (Abs(0x004c5314), Pool(-0x67bc), Word),
    (Abs(0x004c5320), Bits(0x3f800000), Word),
    (Abs(0x004c5328), Pool(-0x67b8), Word),
    (Abs(0x004c5330), Bits(0x3f800000), Word),
    (Abs(0x004c5338), Pool(-0x67b4), Word),
    (Abs(0x004c533c), Bits(0x0), Word),
    (Abs(0x004c5340), Bits(0x3f800000), Word),
    (Abs(0x004c5344), Pool(-0x67b0), Word),
    (Abs(0x004c5348), Pool(-0x67ac), Word),
    (Abs(0x004c52c8), Bits(0x3f800000), Word),
    (Abs(0x004c52d4), Pool(-0x67f0), Word),
    (Abs(0x004c52d8), Bits(0x3f800000), Word),
    (Abs(0x004c52e4), Bits(0x3f800000), Word),
    (Abs(0x004c52e8), Bits(0x0), Word),
    (Abs(0x004c52f4), Bits(0x3f800000), Word),
    (Abs(0x004c52f8), Bits(0x0), Word),
    (Abs(0x004c5304), Bits(0x3f800000), Word),
    (Abs(0x004c5308), Bits(0x0), Word),
    (Abs(0x004c5318), Bits(0x3f800000), Word),
    (Abs(0x004c5324), Bits(0x3f800000), Word),
    (Abs(0x004c5334), Bits(0x3f800000), Word),
    (Abs(0x004c534c), Bits(0x0), Word),
    (Gp(0x1c68), Bits(0x2), Byte),
    (Gp(0x1c58), Bits(0x0), Byte),
    (Gp(0x1c60), Bits(0x1), Byte),
    (Gp(0x1c70), Bits(0x3), Byte),
    (Abs(0x004c536c), Pool(-0x67a8), Word),
    (Abs(0x004c537c), Pool(-0x67a4), Word),
    (Abs(0x004c5350), Bits(0x3f800000), Word),
    (Abs(0x004c5354), Pool(-0x67a0), Word),
    (Abs(0x004c5358), Pool(-0x679c), Word),
    (Abs(0x004c535c), Bits(0x0), Word),
    (Abs(0x004c5360), Bits(0x3f800000), Word),
    (Abs(0x004c5364), Pool(-0x6798), Word),
    (Abs(0x004c5368), Pool(-0x6794), Word),
    (Abs(0x004c5370), Bits(0x3f800000), Word),
    (Abs(0x004c5374), Pool(-0x6790), Word),
    (Abs(0x004c5378), Pool(-0x678c), Word),
    (Abs(0x004c5380), Bits(0x3f800000), Word),
    (Abs(0x004c538c), Bits(0x0), Word),
    (Abs(0x004c5390), Bits(0x3f800000), Word),
    (Abs(0x004c539c), Bits(0x0), Word),
    (Gp(0x1c58), Bits(0x0), Word),
    (Gp(0x1c60), Bits(0x101), Word),
    (Gp(0x1c68), Bits(0x202), Word),
    (Abs(0x004c5384), Bits(0x0), Word),
    (Abs(0x004c5388), Bits(0x3f800000), Word),
    (Abs(0x004c5394), Bits(0x3f800000), Word),
    (Abs(0x004c5398), Bits(0x0), Word),
    (Gp(0x1c54), Bits(0x0), Word),
    (Gp(0x1c50), Bits(0x0), Word),
    (Gp(0x1c70), Bits(0x303), Word),
    (Gp(0x1c78), Bits(0x4), Byte),
    (Gp(0x1c80), Bits(0x5), Byte),
    (Gp(0x1c88), Bits(0x6), Byte),
    (Gp(0x1c98), Bits(0x8), Byte),
    (Gp(0x1ca0), Bits(0x9), Byte),
    (Gp(0x1ca8), Bits(0xa), Byte),
    (Gp(0x1cb0), Bits(0xb), Byte),
    (Gp(0x1cb8), Bits(0xc), Byte),
    (Gp(0x1cc0), Bits(0xd), Byte),
    (Gp(0x1c90), Bits(0x7), Byte),
    (Gp(0x1cb0), Bits(0xb0b), Word),
    (Gp(0x1cb8), Bits(0xc0c), Word),
    (Gp(0x1cc0), Bits(0xd0d), Word),
    (Gp(0x1c78), Bits(0x404), Word),
    (Gp(0x1c80), Bits(0x505), Word),
    (Gp(0x1c88), Bits(0x606), Word),
    (Gp(0x1c90), Bits(0x707), Word),
    (Gp(0x1c98), Bits(0x808), Word),
    (Gp(0x1ca0), Bits(0x909), Word),
    (Gp(0x1ca8), Bits(0xa0a), Word),
    (Abs(0x004c53a0), Bits(0x0), Word),
    (Abs(0x004c53b0), Bits(0xbf800000), Word),
    (Abs(0x004c53c0), Bits(0x0), Word),
    (Abs(0x004c53dc), Bits(0x3f800000), Word),
    (Abs(0x004c53cc), Bits(0x0), Word),
    (Abs(0x004c53d0), Bits(0x0), Word),
    (Abs(0x004c53a4), Bits(0x0), Word),
    (Abs(0x004c53b4), Bits(0x0), Word),
    (Abs(0x004c53c4), Bits(0x3f800000), Word),
    (Abs(0x004c53d4), Bits(0x0), Word),
    (Abs(0x004c53a8), Bits(0x3f800000), Word),
    (Abs(0x004c53b8), Bits(0x0), Word),
    (Abs(0x004c53c8), Bits(0x0), Word),
    (Abs(0x004c53d8), Bits(0x0), Word),
    (Abs(0x004c53ac), Bits(0x0), Word),
    (Abs(0x004c53bc), Bits(0x0), Word),
];

const POST: &[(Dest, Value, Width)] = &[
    (Gp(0x1cd0), Bits(0xff), Byte),
    (Gp(0x1ce4), Bits(0x3d), Word),
    (Gp(0x1ce0), Bits(0x3d), Word),
    (Gp(0x1cd0), Bits(0xffffffff), Word),
];

// --- The matrix chase camera. ------------------------------------------------------------------

/// `void MatrixChaseCameraAlgorithm_Update(this)` (0x1607e0): the per-frame update of the matrix
/// chase camera. It gathers the rider state (`GatherRiderState`, tuning constants in
/// `f12..f19`), takes the horizontal direction from it, else from the rig's forward vector, else
/// the world side vector (both horizontal components below `gp - 0x6bc4`), builds the frame (the
/// normalised direction with z cleared and its perpendicular, world up x direction, normalised),
/// advances the orbit angle at `+0x390` by `gp - 0x6bc0` and wraps it into one turn
/// (`angle - floor(angle / 2pi + 0.5) * 2pi`), puts the focus (the rig's, plus a zero lift) at
/// `+0x20` and the eye on the orbit around it (`cos`, `sin` of the angle times the radius
/// `gp - 0x6bb4` in the frame, `gp - 0x6bb0` along world up) at `+0x40`.
///
/// The gathered state (`info`, 0x68 bytes, its direction at `+0x20`) and the two rig outputs
/// are lent guest memory the register-level callees fill, each read back once.
pub fn matrix_chase_camera_update(c: &mut Cpu, this: u32) -> R<()> {
    // The tuning constants of `GatherRiderState`.
    for (reg, off) in [
        (12, 0x6be4),
        (13, 0x6be0),
        (14, 0x6bdc),
        (15, 0x6bd8),
        (16, 0x6bd4),
        (17, 0x6bd0),
        (18, 0x6bcc),
        (19, 0x6bc8),
    ] {
        c.f[reg] = lit(c, off).0;
    }
    let gathered = lend(c, 0x70, |c, info| -> R<V4> {
        gcall(c, GATHER_RIDER_STATE, [this, info])?;
        Ok(rdq(c, info + INFO_DIRECTION))
    })?;

    // The horizontal direction: the gathered one when it is long enough, else the rig's forward
    // vector, else the world side vector.
    let min = lit(c, 0x6bc4);
    let abs = |v: VuF32| FpuF32(v.0).abs();
    let moving = min.lt(abs(gathered[0])) || min.lt(abs(gathered[1]));
    let mut dir = if moving {
        gathered
    } else {
        let rig = read_chase(c, this, |a| a.target);
        let forward = rig_quad(c, rig, RIG_FORWARD)?;
        if abs(forward[0]).lt(min) && abs(forward[1]).lt(min) {
            rdq(c, WORLD_SIDE)
        } else {
            forward
        }
    };
    dir[2] = VuF32::ZERO;
    let up = rdq(c, WORLD_UP);
    let side = vcross(up, dir);
    let inv = VuF32::div(VuF32::ONE, vlength(dir));
    let dir = vscale(dir, inv);
    let inv = VuF32::div(VuF32::ONE, vlength(side));
    let side = vscale(side, inv);

    // The focus: the rig's, plus a zero lift (up * 0).
    let rig = read_chase(c, this, |a| a.target);
    let rig_focus = rig_quad(c, rig, RIG_FOCUS)?;
    let focus = vadd(rig_focus, vscale(up, VuF32::ZERO));
    with_chase(c, this, |a| a.target_pos = uq(focus));

    // The orbit angle, advanced and wrapped into one turn.
    let step = lit(c, 0x6bc0);
    let turns = lit(c, 0x6bbc);
    let angle = rdf(c, this + MC_ANGLE) + step;
    let shifted = angle * turns + fc(0.5);
    let whole = FpuF32::from_i32(shifted.to_i32());
    let floor = if shifted.lt(whole) {
        whole - FpuF32::ONE
    } else {
        whole
    };
    let full_turn = lit(c, 0x6bb8);
    wrf(c, this + MC_ANGLE, angle - floor * full_turn);

    // The eye on the orbit in the horizontal frame.
    let radius = lit(c, 0x6bb4);
    let angle = rdf(c, this + MC_ANGLE);
    let cos = math(c, MATH_COS, angle)?;
    let along = vscale(dir, vu(cos * radius));
    let moved = vadd(vq(read_chase(c, this, |a| a.target_pos)), along);
    let angle = rdf(c, this + MC_ANGLE);
    let sin = math(c, MATH_SIN, angle)?;
    let across = vscale(side, vu(sin * radius));
    let on_orbit = vadd(moved, across);
    let height = lit(c, 0x6bb0);
    let eye = vadd(on_orbit, vscale(up, vu(height)));
    with_chase(c, this, |a| a.position = uq(eye));
    Ok(())
}

// --- The spline camera. ------------------------------------------------------------------------

/// The spline camera's four control points (guest addresses of `Vec3`s).
pub type SplinePoints = [u32; 4];

/// `SplineCameraAlgorithm* SplineCameraAlgorithm_ctor(this, p1, p2, p3, p4, duration, lead,
/// height, fov)` (0x161060): the spline chase camera's constructor. It builds the chase base,
/// sets the vtable `0x45b968` and the three cubic splines (x, y, z at `+0x390`, `+0x39c`,
/// `+0x3a8`), keeps the lead, height and field of view (`+0x3c0`, `+0x3c4`, `+0x0`), feeds the
/// four control points into each spline at the times `0`, `duration * (gp - 0x6b6c)`,
/// `duration * (gp - 0x6b68)` and `duration`, then walks the path in 100 samples
/// (`duration * i * (gp - 0x6b70)`, at most `duration`) summing the segment lengths; the speed
/// at `+0x3bc` is that length times `gp - 0x6b64` per `duration`. Returns `this`.
pub fn spline_camera_ctor(
    c: &mut Cpu,
    this: u32,
    points: SplinePoints,
    duration: FpuF32,
    lead: FpuF32,
    height: FpuF32,
    fov: FpuF32,
) -> R<u32> {
    let splines = [this + SC_SPLINE_X, this + SC_SPLINE_Y, this + SC_SPLINE_Z];
    crate::cameratriggerfactory::call_chase_camera_algorithm_ctor(c, this)?;
    wr32(c, this + CA_VTABLE, VTABLE_BASE - 0x4698);
    for spline in splines {
        gcall(c, SPLINE_CTOR, [spline])?;
    }
    wrf(c, this + SC_LEAD, lead);
    wrf(c, this + SC_HEIGHT, height);
    with_chase(c, this, |a| {
        a.fov = fov.0;
        a.algorithm_type = 0x4b;
    });
    for spline in splines {
        ssx3_game_bx::cubicspline_3::call_c_csi_cubic_spline_init(c, spline, 4)?;
    }

    // The control points: one spline per axis, one point per corner at its time.
    let first = lit(c, 0x6b6c);
    let second = lit(c, 0x6b68);
    let times = [FpuF32::ZERO, duration * first, duration * second, duration];
    for (axis, spline) in splines.into_iter().enumerate() {
        for (point, time) in points.into_iter().zip(times) {
            let value = rd32(c, point + 4 * axis as u32);
            ssx3_game_bx::cubicspline::call_c_csi_cubic_spline_add_point(c, spline, time.0, value)?;
        }
    }
    wrf(c, this + SC_END, duration);
    wr32(c, this + SC_TIME, 0);

    // The path length over 100 samples.
    let scale = lit(c, 0x6b70);
    let mut previous = spline_point(c, this, FpuF32::ZERO)?;
    let mut total = FpuF32::ZERO;
    for i in 1..=100 {
        let t = (duration * FpuF32::from_i32(i) * scale).min(duration);
        let point = spline_point(c, this, t)?;
        total = total + fp(vlength(vsub(point, previous)));
        previous = point;
    }
    let per_time = lit(c, 0x6b64);
    wrf(c, this + SC_SPEED, (total * per_time).div(duration));
    Ok(this)
}

/// `void SplineCameraAlgorithm_Update(this)` (0x1613f0): the per-frame update of the spline
/// chase camera. It advances the time along the path at `+0x3b8` by `gp - 0x6b60` (at most the
/// path length `+0x3b4`) and samples the three splines there; when the sample is away from the
/// current eye (`+0x40`) the time is eased toward it (`t0 + (t - t0) / (length / (speed * dt))`,
/// again at most the path length) and the eye is the sample at the eased time. The focus at
/// `+0x20` is the rig's focus, `+0x3c4` up along world up, plus `+0x3c0` along the rig's forward
/// vector.
///
/// The rig fills its two outputs (the focus, the forward vector) through pointers: lent
/// quadwords, each read back once.
pub fn spline_camera_update(c: &mut Cpu, this: u32) -> R<()> {
    let dt = lit(c, 0x6b60);
    let time = rdf(c, this + SC_TIME);
    let end = rdf(c, this + SC_END);
    let t = (time + dt).min(end);
    let previous = vq(read_chase(c, this, |a| a.position));
    let step = rdf(c, this + SC_SPEED) * dt;
    let sample = spline_point(c, this, t)?;
    let length = fp(vlength(vsub(sample, previous)));
    if FpuF32::ZERO.lt(length) {
        let rate = length.div(step);
        let time = rdf(c, this + SC_TIME);
        let end = rdf(c, this + SC_END);
        let eased = (time + (t - time).div(rate)).min(end);
        wrf(c, this + SC_TIME, eased);
        let eye = spline_point(c, this, eased)?;
        with_chase(c, this, |a| a.position = uq(eye));
    }

    // The focus: the rig's, lifted along world up, and led along the rig's forward vector.
    let rig = read_chase(c, this, |a| a.target);
    let rig_focus = rig_quad(c, rig, RIG_FOCUS)?;
    let height = rdf(c, this + SC_HEIGHT);
    let up = rdq(c, WORLD_UP);
    let lifted = vadd(rig_focus, vscale(up, vu(height)));
    let rig = read_chase(c, this, |a| a.target);
    let lead = rdf(c, this + SC_LEAD);
    let forward = rig_quad(c, rig, RIG_FORWARD)?;
    let focus = vadd(lifted, vscale(forward, vu(lead)));
    with_chase(c, this, |a| a.target_pos = uq(focus));
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: put the result and the caller's return address back
/// (nothing if a callee unwound).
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

fn a_matrix_chase_camera_algorithm_dtor(c: &mut Cpu) {
    adapt(c, e_matrix_chase_camera_algorithm_dtor)
}

fn e_matrix_chase_camera_algorithm_dtor(c: &mut Cpu, a: &Args) -> Done {
    matrix_chase_camera_algorithm_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_relative_chase_camera_algorithm_dtor(c: &mut Cpu) {
    adapt(c, e_relative_chase_camera_algorithm_dtor)
}

fn e_relative_chase_camera_algorithm_dtor(c: &mut Cpu, a: &Args) -> Done {
    relative_chase_camera_algorithm_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_idle_chase_camera_algorithm_dtor(c: &mut Cpu) {
    adapt(c, e_idle_chase_camera_algorithm_dtor)
}

fn e_idle_chase_camera_algorithm_dtor(c: &mut Cpu, a: &Args) -> Done {
    idle_chase_camera_algorithm_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_lazy_chase_camera_algorithm_dtor(c: &mut Cpu) {
    adapt(c, e_lazy_chase_camera_algorithm_dtor)
}

fn e_lazy_chase_camera_algorithm_dtor(c: &mut Cpu, a: &Args) -> Done {
    lazy_chase_camera_algorithm_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_look_back_chase_camera_algorithm_dtor(c: &mut Cpu) {
    adapt(c, e_look_back_chase_camera_algorithm_dtor)
}

fn e_look_back_chase_camera_algorithm_dtor(c: &mut Cpu, a: &Args) -> Done {
    look_back_chase_camera_algorithm_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_mid_right_chase_camera_algorithm_dtor(c: &mut Cpu) {
    adapt(c, e_mid_right_chase_camera_algorithm_dtor)
}

fn e_mid_right_chase_camera_algorithm_dtor(c: &mut Cpu, a: &Args) -> Done {
    mid_right_chase_camera_algorithm_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_mid_left_chase_camera_algorithm_dtor(c: &mut Cpu) {
    adapt(c, e_mid_left_chase_camera_algorithm_dtor)
}

fn e_mid_left_chase_camera_algorithm_dtor(c: &mut Cpu, a: &Args) -> Done {
    mid_left_chase_camera_algorithm_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_camera_algorithm_dtor(c: &mut Cpu) {
    adapt(c, e_camera_algorithm_dtor)
}

fn e_camera_algorithm_dtor(c: &mut Cpu, a: &Args) -> Done {
    camera_algorithm_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_manual_cam_algo_base_dtor(c: &mut Cpu) {
    adapt(c, e_manual_cam_algo_base_dtor)
}

fn e_manual_cam_algo_base_dtor(c: &mut Cpu, a: &Args) -> Done {
    manual_cam_algo_base_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_manual_cam_algo_dtor(c: &mut Cpu) {
    adapt(c, e_manual_cam_algo_dtor)
}

fn e_manual_cam_algo_dtor(c: &mut Cpu, a: &Args) -> Done {
    manual_cam_algo_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_editor_cam_algo_dtor(c: &mut Cpu) {
    adapt(c, e_editor_cam_algo_dtor)
}

fn e_editor_cam_algo_dtor(c: &mut Cpu, a: &Args) -> Done {
    editor_cam_algo_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_rider_camera_algorithm_dtor(c: &mut Cpu) {
    adapt(c, e_rider_camera_algorithm_dtor)
}

fn e_rider_camera_algorithm_dtor(c: &mut Cpu, a: &Args) -> Done {
    rider_camera_algorithm_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_camera_base_dtor(c: &mut Cpu) {
    adapt(c, e_camera_base_dtor)
}

fn e_camera_base_dtor(c: &mut Cpu, a: &Args) -> Done {
    camera_base_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_chase_cam_controller_restore_default_algorithm(c: &mut Cpu) {
    adapt(c, e_chase_cam_controller_restore_default_algorithm)
}

fn e_chase_cam_controller_restore_default_algorithm(c: &mut Cpu, a: &Args) -> Done {
    chase_cam_controller_restore_default_algorithm(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_chase_cam_controller_end_script_camera(c: &mut Cpu) {
    adapt(c, e_chase_cam_controller_end_script_camera)
}

fn e_chase_cam_controller_end_script_camera(c: &mut Cpu, a: &Args) -> Done {
    chase_cam_controller_end_script_camera(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_chase_camera_algorithm_static_init(c: &mut Cpu) {
    adapt(c, e_chase_camera_algorithm_static_init)
}

fn e_chase_camera_algorithm_static_init(c: &mut Cpu, a: &Args) -> Done {
    chase_camera_algorithm_static_init(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_matrix_chase_camera_update(c: &mut Cpu) {
    adapt(c, e_matrix_chase_camera_update)
}

fn e_matrix_chase_camera_update(c: &mut Cpu, a: &Args) -> Done {
    matrix_chase_camera_update(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_spline_camera_update(c: &mut Cpu) {
    adapt(c, e_spline_camera_update)
}

fn e_spline_camera_update(c: &mut Cpu, a: &Args) -> Done {
    spline_camera_update(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_chase_camera_algorithm_global_ctors(c: &mut Cpu) {
    adapt(c, e_chase_camera_algorithm_global_ctors)
}

fn e_chase_camera_algorithm_global_ctors(c: &mut Cpu, _: &Args) -> Done {
    chase_camera_algorithm_global_ctors(c)?;
    Ok(Out::VOID)
}

fn a_spline_camera_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (duration, lead, height, fov) = (farg(c, 0), farg(c, 1), farg(c, 2), farg(c, 3));
    let points = [arg(c, 1), arg(c, 2), arg(c, 3), arg(c, 4)];
    let r = spline_camera_ctor(c, arg(c, 0), points, duration, lead, height, fov);
    done(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
/// ChaseCameraAlgorithm_StaticInit called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_chase_camera_algorithm_static_init(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001673f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_chase_camera_algorithm_static_init)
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
        let r = chase_camera_algorithm_static_init(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0016_07a0,
        a_matrix_chase_camera_algorithm_dtor,
        "MatrixChaseCameraAlgorithm_dtor",
    ),
    (
        0x0016_0bb8,
        a_relative_chase_camera_algorithm_dtor,
        "RelativeChaseCameraAlgorithm_dtor",
    ),
    (
        0x0016_16e8,
        a_idle_chase_camera_algorithm_dtor,
        "IdleChaseCameraAlgorithm_dtor",
    ),
    (
        0x0016_1f50,
        a_chase_cam_controller_end_script_camera,
        "ChaseCamController_EndScriptCamera",
    ),
    (
        0x0016_2290,
        a_chase_cam_controller_restore_default_algorithm,
        "ChaseCamController_RestoreDefaultAlgorithm",
    ),
    (
        0x0016_73f8,
        a_chase_camera_algorithm_static_init,
        "ChaseCameraAlgorithm_StaticInit",
    ),
    (0x0016_7de8, a_camera_algorithm_dtor, "CameraAlgorithm_dtor"),
    (
        0x0016_7ea0,
        a_manual_cam_algo_base_dtor,
        "ManualCamAlgoBase_dtor",
    ),
    (0x0016_7f10, a_manual_cam_algo_dtor, "ManualCamAlgo_dtor"),
    (0x0016_7f40, a_editor_cam_algo_dtor, "EditorCamAlgo_dtor"),
    (
        0x0016_7f70,
        a_rider_camera_algorithm_dtor,
        "RiderCameraAlgorithm_dtor",
    ),
    (0x0016_8030, a_camera_base_dtor, "CameraBase_dtor"),
    (
        0x0016_8298,
        a_chase_camera_algorithm_global_ctors,
        "ChaseCameraAlgorithm_GlobalCtors",
    ),
    (
        0x0016_82f8,
        a_lazy_chase_camera_algorithm_dtor,
        "LazyChaseCameraAlgorithm_dtor",
    ),
    (
        0x0016_8690,
        a_look_back_chase_camera_algorithm_dtor,
        "LookBackChaseCameraAlgorithm_dtor",
    ),
    (
        0x0016_8a08,
        a_mid_right_chase_camera_algorithm_dtor,
        "MidRightChaseCameraAlgorithm_dtor",
    ),
    (
        0x0016_8d18,
        a_mid_left_chase_camera_algorithm_dtor,
        "MidLeftChaseCameraAlgorithm_dtor",
    ),
    (
        0x0016_07e0,
        a_matrix_chase_camera_update,
        "MatrixChaseCameraAlgorithm_Update",
    ),
    (
        0x0016_1060,
        a_spline_camera_ctor,
        "SplineCameraAlgorithm_ctor",
    ),
    (
        0x0016_13f0,
        a_spline_camera_update,
        "SplineCameraAlgorithm_Update",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill, put_vec};
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 150;
    /// The gate word of the fakes (the real bodies run when it is off).
    const GATE: u32 = DATA + 0xc000;
    const MAGIC: u32 = 0xca35_0005;
    /// The rig method fake: call counter and the script of the quads it writes.
    const RIGQ_N: u32 = DATA + 0xc010;
    const RIGQ: u32 = DATA + 0xc040;
    /// The direction `GatherRiderState` writes into the info record.
    const INFO_DIR: u32 = DATA + 0xc0a0;
    /// The algorithm / controller under test, the owner rig with its vtable, the spline points.
    const OBJ: u32 = DATA + 0xd000;
    const OWNER: u32 = DATA + 0xe000;
    /// Chase algorithm offsets: the owner rig (`target`) and the eye (`position`).
    const CA_RIG: u32 = 0x30;
    const CA_EYE: u32 = 0x40;
    const VT: u32 = DATA + 0xe100;
    const PTS: u32 = DATA + 0xe200;
    /// A guest function with an override slot, used as the rig's method.
    const RIG_QUAD: u32 = 0x0015_f680;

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

    /// A lane around the direction thresholds (zero, just below and above 0.001).
    fn small(r: &mut Rng) -> u32 {
        pickf(r, &[0.0, 0.0005, -0.0005, 0.3, -2.0, 1.5])
    }

    fn put_lit(c: &mut Cpu, off: u32, v: u32) {
        put32(c, GAME_GP - off, v);
    }

    fn rq(c: &mut Cpu, r: &mut Rng, a: u32) {
        let v = [rf(r), rf(r), rf(r), rf(r)];
        put_vec(c, a, v);
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0xca35_0000 ^ entry as u64, 0);
                c.pc = entry;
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

    fn answer_f(c: &mut Cpu, bits: u32) {
        c.f[0] = bits;
        c.pc = c.g[RA][0] as u32;
    }

    /// What the faked `cCSICubicSpline_Evaluate` answers: a function of the time and of the
    /// spline (its address), so the three axes differ.
    fn eval_value(t: FpuF32, spline: u32) -> FpuF32 {
        t * fc(0.75) + fc(0.125) * FpuF32::from_i32(((spline >> 2) & 7) as i32)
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
        fake_chase_dtor s01 OVERRIDE_00162458 f_00162458__generated |c| answer(c, 0);
        fake_chase_ctor s01 OVERRIDE_00162318 f_00162318__generated |c| answer(c, 0);
        fake_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| answer(c, 0);
        fake_set_algorithm s01 OVERRIDE_0015D050 f_0015d050__generated |c| answer(c, 0);
        fake_shake s01 OVERRIDE_0015E2A8 f_0015e2a8__generated |c| answer(c, 0);
        fake_static_init s02 OVERRIDE_001673F8 f_001673f8__generated |c| answer(c, 0);
        fake_gather s01 OVERRIDE_00162568 f_00162568__generated |c| {
            let q = c.bus.read128(INFO_DIR);
            let info = c.g[A1][0] as u32;
            c.bus.write128(info + INFO_DIRECTION, q);
            answer(c, 0)
        };
        fake_rig_quad s01 OVERRIDE_0015F680 f_0015f680__generated |c| {
            let n = c.bus.read32(RIGQ_N);
            c.bus.write32(RIGQ_N, n + 1);
            let q = c.bus.read128(RIGQ + 0x10 * (n % 4));
            let out = c.g[A0][0] as u32;
            c.bus.write128(out, q);
            answer(c, 0)
        };
        fake_cos s10 OVERRIDE_0031C040 f_0031c040__generated |c| {
            let x = FpuF32(c.f[12]);
            answer_f(c, (x * fc(0.5) + fc(0.25)).0)
        };
        fake_sin s10 OVERRIDE_0031BF60 f_0031bf60__generated |c| {
            let x = FpuF32(c.f[12]);
            answer_f(c, (x * fc(0.75) - fc(0.125)).0)
        };
        fake_spline_ctor s10 OVERRIDE_0031D5E8 f_0031d5e8__generated |c| answer(c, 0);
        fake_spline_init s10 OVERRIDE_0031D700 f_0031d700__generated |c| answer(c, 0);
        fake_spline_add s10 OVERRIDE_0031D7E0 f_0031d7e0__generated |c| answer(c, 0);
        fake_spline_eval s10 OVERRIDE_0031DEE0 f_0031dee0__generated |c| {
            let t = FpuF32(c.f[12]);
            let spline = c.g[A0][0] as u32;
            answer_f(c, eval_value(t, spline).0)
        };
    }

    /// The owner rig at `OBJ + 0x30` with its vtable (both slots at a random `this` delta point
    /// at the faked rig method) and the script of quads the method writes.
    fn owner(c: &mut Cpu, r: &mut Rng) {
        put32(c, OBJ + CA_RIG, OWNER);
        put32(c, OWNER, VT);
        for off in [RIG_FOCUS, RIG_FORWARD] {
            let delta = (r.next_u32() as i16 as i32 & !3) as u32;
            c.bus.write16(VT + off, delta as u16);
            put32(c, VT + off + 4, RIG_QUAD);
        }
        for i in 0..4 {
            let v = [small(r), small(r), small(r), small(r)];
            put_vec(c, RIGQ + 0x10 * i, v);
        }
        put32(c, RIGQ_N, 0);
    }

    // --- The deleting destructors. ---------------------------------------------------------------

    /// The vtable store, the chase destructor with the flags it was given (garbage object so
    /// every store shows).
    macro_rules! chained_test {
        ($test:ident, $addr:expr, $gen:ident, $adapter:ident) => {
            #[test]
            fn $test() {
                run($adapter, $addr, SEEDS, &|c, r, _| {
                    arm(c);
                    fill(c, r, OBJ, 0xa0 / 4);
                    let flags = pick(r, &[0, 1, 2, 3, 0x1_0001, 0xffff_ffff]);
                    args(c, &[OBJ, flags]);
                });
            }
        };
        ($test:ident, $addr:expr, $shard:ident, $gen:ident, $adapter:ident) => {
            #[test]
            fn $test() {
                run($adapter, $addr, SEEDS, &|c, r, _| {
                    arm(c);
                    fill(c, r, OBJ, 0xa0 / 4);
                    let flags = pick(r, &[0, 1, 2, 3, 0x1_0001, 0xffff_ffff]);
                    args(c, &[OBJ, flags]);
                });
            }
        };
    }

    chained_test!(
        matrix_chase_camera_algorithm_dtor_boundary,
        0x0016_07a0,
        f_001607a0__generated,
        a_matrix_chase_camera_algorithm_dtor
    );
    chained_test!(
        relative_chase_camera_algorithm_dtor_boundary,
        0x0016_0bb8,
        f_00160bb8__generated,
        a_relative_chase_camera_algorithm_dtor
    );
    chained_test!(
        idle_chase_camera_algorithm_dtor_boundary,
        0x0016_16e8,
        f_001616e8__generated,
        a_idle_chase_camera_algorithm_dtor
    );
    chained_test!(
        lazy_chase_camera_algorithm_dtor_boundary,
        0x0016_82f8,
        s02,
        f_001682f8__generated,
        a_lazy_chase_camera_algorithm_dtor
    );
    chained_test!(
        look_back_chase_camera_algorithm_dtor_boundary,
        0x0016_8690,
        s02,
        f_00168690__generated,
        a_look_back_chase_camera_algorithm_dtor
    );
    chained_test!(
        mid_right_chase_camera_algorithm_dtor_boundary,
        0x0016_8a08,
        s02,
        f_00168a08__generated,
        a_mid_right_chase_camera_algorithm_dtor
    );
    chained_test!(
        mid_left_chase_camera_algorithm_dtor_boundary,
        0x0016_8d18,
        s02,
        f_00168d18__generated,
        a_mid_left_chase_camera_algorithm_dtor
    );

    /// The vtable store (at `+0x10`, or `+0x90` for the camera base) and the delete with the
    /// free flag set (bit 0) or not.
    macro_rules! deleting_test {
        ($test:ident, $addr:expr, $gen:ident, $adapter:ident) => {
            #[test]
            fn $test() {
                run($adapter, $addr, SEEDS, &|c, r, _| {
                    arm(c);
                    fill(c, r, OBJ, 0xa0 / 4);
                    let flags = pick(r, &[0, 1, 2, 3, 0x1_0001, 0xffff_ffff, 0xffff_fffe]);
                    args(c, &[OBJ, flags]);
                });
            }
        };
    }

    deleting_test!(
        camera_algorithm_dtor_boundary,
        0x0016_7de8,
        f_00167de8__generated,
        a_camera_algorithm_dtor
    );
    deleting_test!(
        manual_cam_algo_base_dtor_boundary,
        0x0016_7ea0,
        f_00167ea0__generated,
        a_manual_cam_algo_base_dtor
    );
    deleting_test!(
        manual_cam_algo_dtor_boundary,
        0x0016_7f10,
        f_00167f10__generated,
        a_manual_cam_algo_dtor
    );
    deleting_test!(
        editor_cam_algo_dtor_boundary,
        0x0016_7f40,
        f_00167f40__generated,
        a_editor_cam_algo_dtor
    );
    deleting_test!(
        rider_camera_algorithm_dtor_boundary,
        0x0016_7f70,
        f_00167f70__generated,
        a_rider_camera_algorithm_dtor
    );
    deleting_test!(
        camera_base_dtor_boundary,
        0x0016_8030,
        f_00168030__generated,
        a_camera_base_dtor
    );

    // --- The controller. -------------------------------------------------------------------------

    /// The switch to the stored algorithm (garbage words).
    #[test]
    fn restore_default_algorithm_boundary() {
        run(
            a_chase_cam_controller_restore_default_algorithm,
            0x0016_2290,
            SEEDS,
            &|c, r, _| {
                arm(c);
                fill(c, r, OBJ, 0x50 / 4);
                args(c, &[OBJ]);
            },
        );
    }

    /// Every combination of the flag bits (bit 2 set or not, bits 0 and 1 cleared), random
    /// algorithm and argument words.
    #[test]
    fn end_script_camera_boundary() {
        run(
            a_chase_cam_controller_end_script_camera,
            0x0016_1f50,
            SEEDS,
            &|c, r, _| {
                arm(c);
                fill(c, r, OBJ, 0x50 / 4);
                let flags = pick(r, &[0, 1, 2, 3, 4, 5, 6, 7, 0xffff_ffff, 0x1234_5678]);
                put32(c, OBJ + CC_FLAGS, flags);
                args(c, &[OBJ]);
            },
        );
    }

    // --- The static set-up. ----------------------------------------------------------------------

    /// Priority 0xffff or not, `initialize` zero or not; garbage in the pool words (so every
    /// stored value shows) and in the tables (so every store shows).
    #[test]
    fn static_init_boundary() {
        run(
            a_chase_camera_algorithm_static_init,
            0x0016_73f8,
            SEEDS,
            &|c, r, _| {
                arm(c);
                fill(c, r, GAME_GP - 0x68a0, 0x120 / 4);
                fill(c, r, 0x004c_5020, 0x3c0 / 4);
                fill(c, r, GAME_GP + 0x1c50, 0xa0 / 4);
                let initialize = pick(r, &[0, 1, 2, 0xffff_ffff]);
                let priority = pick(r, &[0xffff, 0xffff, 0xffff, 0, 1, 0xfffe, 0x1_ffff]);
                args(c, &[initialize, priority]);
            },
        );
    }

    /// The call with `initialize = 1`, `priority = 0xffff`.
    #[test]
    fn global_ctors_boundary() {
        run(
            a_chase_camera_algorithm_global_ctors,
            0x0016_8298,
            20,
            &|c, _, _| {
                arm(c);
            },
        );
    }

    // --- The matrix chase camera. ----------------------------------------------------------------

    /// The gathered direction long enough (either component above the threshold), else the rig's
    /// forward vector (long enough, or both components below it: the world side vector); the
    /// angle in and out of the wrap (negative angles below -pi take the `floor` correction); a
    /// rig with a nonzero `this` delta.
    #[test]
    fn matrix_chase_camera_update_boundary() {
        run(
            a_matrix_chase_camera_update,
            0x0016_07e0,
            SEEDS,
            &|c, r, _| {
                arm(c);
                fill(c, r, OBJ, 0x3a0 / 4);
                owner(c, r);
                for off in [
                    0x6be4, 0x6be0, 0x6bdc, 0x6bd8, 0x6bd4, 0x6bd0, 0x6bcc, 0x6bc8,
                ] {
                    let v = rf(r);
                    put_lit(c, off, v);
                }
                let min = pickf(r, &[0.001, 0.0002, 0.5]);
                put_lit(c, 0x6bc4, min);
                let step = pickf(r, &[0.0613524, -0.5, 7.0]);
                put_lit(c, 0x6bc0, step);
                let turns = pickf(r, &[0.15915494, 0.5, -0.3]);
                put_lit(c, 0x6bbc, turns);
                let full = pickf(r, &[6.2831855, 1.0, 0.0]);
                put_lit(c, 0x6bb8, full);
                let radius = pickf(r, &[216.2318, 0.0, -3.0]);
                put_lit(c, 0x6bb4, radius);
                let height = pickf(r, &[-0.5597707, 1.0]);
                put_lit(c, 0x6bb0, height);
                let angle = pickf(r, &[0.0, 1.0, -10.0, 100.0, -0.1, 3.0, -7.0, 20.0]);
                put32(c, OBJ + MC_ANGLE, angle);
                let info = [small(r), small(r), rf(r), rf(r)];
                put_vec(c, INFO_DIR, info);
                rq(c, r, WORLD_UP);
                rq(c, r, WORLD_SIDE);
                args(c, &[OBJ]);
            },
        );
    }

    // --- The spline camera. ----------------------------------------------------------------------

    /// Durations including zero (a zero division), the sample scale at and below one hundredth
    /// (the sample time clamped to the duration or not), random control points.
    #[test]
    fn spline_camera_ctor_boundary() {
        run(a_spline_camera_ctor, 0x0016_1060, SEEDS, &|c, r, _| {
            arm(c);
            fill(c, r, OBJ, 0x3d0 / 4);
            for i in 0..16 {
                let v = r.f32(50.0);
                put32(c, PTS + 4 * i, v);
            }
            let scale = pickf(r, &[0.01, 0.5, 0.0]);
            put_lit(c, 0x6b70, scale);
            let first = pickf(r, &[0.3333333, 0.25]);
            put_lit(c, 0x6b6c, first);
            let second = pickf(r, &[0.6666667, 0.75]);
            put_lit(c, 0x6b68, second);
            let per_time = pickf(r, &[1.0, 2.0, 0.5]);
            put_lit(c, 0x6b64, per_time);
            args(c, &[OBJ, PTS, PTS + 0x10, PTS + 0x20, PTS + 0x30]);
            c.f[12] = pickf(r, &[1.0, 2.0, 0.5, 10.0, 0.0, 3.0]);
            c.f[13] = rf(r);
            c.f[14] = rf(r);
            c.f[15] = rf(r);
        });
    }

    /// The sample away from the eye (the time is eased and the eye replaced) and on it (nothing
    /// moves: the previous eye is set to the sample itself); the time at and below the path
    /// length; a zero speed; a rig with a nonzero `this` delta.
    #[test]
    fn spline_camera_update_boundary() {
        run(a_spline_camera_update, 0x0016_13f0, SEEDS, &|c, r, _| {
            arm(c);
            fill(c, r, OBJ, 0x3d0 / 4);
            owner(c, r);
            let dt = pickf(r, &[0.016666668, 0.5, 0.0]);
            put_lit(c, 0x6b60, dt);
            let time = pickf(r, &[0.0, 0.5, 1.0, 5.0, -1.0]);
            let end = pickf(r, &[0.5, 1.0, 10.0, 0.0]);
            let speed = pickf(r, &[0.0, 1.0, 2.5, 60.0]);
            put32(c, OBJ + SC_TIME, time);
            put32(c, OBJ + SC_END, end);
            put32(c, OBJ + SC_SPEED, speed);
            let (lead, height) = (rf(r), rf(r));
            put32(c, OBJ + SC_LEAD, lead);
            put32(c, OBJ + SC_HEIGHT, height);
            if r.next_u32() % 4 == 0 {
                // The eye already on the sample the update will take.
                let t = (FpuF32(time) + FpuF32(dt)).min(FpuF32(end));
                let on = [
                    eval_value(t, OBJ + SC_SPLINE_X).0,
                    eval_value(t, OBJ + SC_SPLINE_Y).0,
                    eval_value(t, OBJ + SC_SPLINE_Z).0,
                    0x3f80_0000,
                ];
                put_vec(c, OBJ + CA_EYE, on);
            } else {
                rq(c, r, OBJ + CA_EYE);
            }
            rq(c, r, WORLD_UP);
            args(c, &[OBJ]);
        });
    }
}
