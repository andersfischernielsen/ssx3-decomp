//! `src/camera/camera.cpp`, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-camera-camera-1`): the manual camera controller's algorithm switch, the camera's
//! chase-controller reset, destructor and collision avoidance, the rider camera target's
//! getters, the camera algorithm constructors, the roll jitterer (`CameraWobble`) and the chase
//! algorithm's jump and landing curve blend.
//!
//! The camera's own words (`GameCamera`, typed state: `ssx3_game_base::race`) are Rust values,
//! and so are the chase algorithms' fields (`ChaseAlgorithm`: `read_chase` / `with_chase`; the
//! `cCameraAlgorithm` base words of any algorithm class go through `read_algorithm_base` /
//! `algorithm_base`). The camera's vtable and collision hint, the controllers, the algorithms'
//! vtables, embedded splines and subclass fields past `+0x390`, and the rider camera target stay
//! in guest RAM where the register-level code still reads them, through named offsets. Calls into code that is
//! still register-level (the controller functions, the algorithm constructors, the maths
//! library, the collision world, the spline library, the rig's virtual methods) stay `gcall`s /
//! `gvcall`s by address, so the call logs match the old bodies'; the float arguments of those
//! calls (`f12`, `f13`) are set where the old body set them and left alone where it did not
//! (the boundary oracle compares them at every call).
//!
//! Floats: FPU arithmetic goes through [`FpuF32`] in the old operation order. The VU0 macro
//! code (vector add, subtract, scale by a register, the four-lane length / dot product built
//! from `adda` / `madda` / `madd` with `vf6.x = 1`, the cross product from `opmula` / `opmsub`)
//! goes through [`VuF32`] lane by lane in the old instruction order; the vector scratch of the
//! old bodies is a Rust value, except where a register-level callee reads or fills it through a
//! pointer: those buffers are lent guest memory (`scratch::lend`), read back at once.
//!
//! The game rate (`ssx3_game_base::tick`): the hand-written ports converted three things, kept
//! here and bit-exact at 60: the collision lift's decay (`0.97` per update becomes
//! `0.97^(60/rate)`), the takeoff countdown of the jump curves (it counts 60 Hz frames:
//! `tick::frame60_due`, and the air time is `(16 - n) * 1/60` whatever the step) and the carried
//! velocities' decay after a landing.
//!
//! Not reproduced on purpose: cycle charges, event delivery, stack frames (only the lent buffers
//! above), VU0 register and accumulator leftovers, FCC leftovers and the scratch values the old
//! bodies left in registers.

use crate::abi::{arg, farg, ret, set_fret, set_ret};
use crate::call::{Unwound, gcall, gvcall};
use crate::chase_post::{ChaseTuning, store_tuning};
use crate::ps2f::{FpuF32, Vec4, VuF32, lanes as vec_lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::camera_target::{
    adopt_rider_camera_target, target_rider, with_rider_camera_target,
};
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::input::read_input;
use ssx3_game_base::race::{
    Ai, ChaseAlgorithm, GameCamera, GameModule, IntHint, algorithm_base, camera_base,
    read_air_predictor, read_algorithm_base, read_chase, read_rider, with_chase,
};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::section_cache::{move_view, set_view_in_use, streamer};
use ssx3_game_base::tick;
use ssx3_game_base::view_man::{read_view_man, view_camera, view_count};
use ssx3_game_base::world::current_cache;

pub mod preview;

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

/// `Default_3ChaseCameraAlgorithm_dtor(algorithm, 2)`.
const DEFAULT3_DTOR: u32 = 0x0017_6da8;
/// `ManualCamAlgoBase_ctor(this)` and `ChaseCameraAlgorithm_ctor(this)`.
const MANUAL_BASE_CTOR: u32 = 0x0015_f938;
const CHASE_ALGORITHM_CTOR: u32 = 0x0016_2318;
/// `Rand_NextMain()`.
const RAND: u32 = 0x0031_77f0;
/// `Math_Cos(x)` / `Math_Sin(x)` (`f12` in, `f0` out).
const MATH_COS: u32 = 0x0031_c040;
const MATH_SIN: u32 = 0x0031_bf60;

// --- Guest data. -------------------------------------------------------------------------------

/// The value of `gp` the game runs with (globals are addressed relative to it).
const GP_BASE: u32 = 0x004a_30f0;
/// `SSXApp` (`gp - 0x848`): its `Game` (`+0x84`); the game's collision world (`+0x20`) and its
/// camera object (`+0x84`).
const SSX_APP: u32 = GP_BASE - 0x848;
const APP_GAME: u32 = 0x84;
#[cfg(test)]
const GAME_WORLD: u32 = 0x20;
#[cfg(test)]
const GAME_CAMERAS: u32 = 0x84;
/// World up (`0x4ff160`), the side axis next to it (`0x4ff140`), the zero offset
/// (`0x4ff120`), the manual camera's axis quad (`0x4ff130`).
const WORLD_UP: u32 = 0x004f_f160;
const WORLD_SIDE: u32 = 0x004f_f140;
const WOBBLE_ZERO: u32 = 0x004f_f120;
const MANUAL_AXIS: u32 = 0x004f_f130;

// The camera (`GameCamera`).
const CAM_VTABLE: u32 = 0x90;
#[cfg(test)]
const CAM_CONTROLLER_A: u32 = 0xa4;
#[cfg(test)]
const CAM_CONTROLLER_B: u32 = 0xa8;
#[cfg(test)]
const CAM_CONTROLLER_C: u32 = 0xac;
const CAM_DEFAULT3: u32 = GameCamera::ALGORITHM;
/// The look-at point and the eye the collision avoidance moves are the embedded chase
/// algorithm's (`cam_look_at`, `cam_eye`).
#[cfg(test)]
const CAM_LOOK_AT: u32 = 0xe0;
#[cfg(test)]
const CAM_EYE: u32 = 0x100;
#[cfg(test)]
const CAM_LIFT: u32 = 0x460;
#[cfg(test)]
const CAM_CONTACT_NORMAL: u32 = 0x470;
#[cfg(test)]
const CAM_SAFE_EYE: u32 = 0x490;
#[cfg(test)]
const CAM_BLOCKED: u32 = 0x4a0;
#[cfg(test)]
const CAM_SNAP: u32 = 0x4a4;
/// The vtables the destructor installs.
const CAM_VTABLE_DESTROYING: u32 = 0x0045_b888;
const CAM_VTABLE_BASE: u32 = 0x0045_b8b0;

// The rider camera target (`camera_target::RiderCameraTarget`): its rider.
#[cfg(test)]
const TARGET_RIDER: u32 = 0x4;

// The roll jitterer (`CameraWobble`).
const WB_NEXT: u32 = 0x8;
const WB_CUR: u32 = 0x14;
const WB_AMOUNT: u32 = 0x1c;
const WB_TIMER: u32 = 0x24;
const WB_PERIOD: u32 = 0x2c;

// The chase algorithm (`ChaseCameraAlgorithm`) fields of the jump curves are the typed
// `ChaseAlgorithm`'s; what stays addressed is the takeoff countdown (the key of its 60 Hz clock)
// and the embedded splines.
/// The takeoff countdown (60 Hz frames): `air_cam_setup_countdown`.
const CA_TIMER: u32 = 0x2c4;
/// The two landing splines and the two jump splines (0xc bytes each).
const CA_LAND_SPLINE_A: u32 = 0x304;
const CA_LAND_SPLINE_B: u32 = 0x310;
const CA_SPLINE_A: u32 = 0x31c;
const CA_SPLINE_B: u32 = 0x328;
/// The chase set-up's flag (`info + 0x60`).
const INFO_SET: u32 = 0x60;
/// The globals the landing writes: `gp - 0x1e68` (flag), `gp + 0x1ce8` / `gp + 0x1cec` (the
/// landing splines in use).
const G_LANDING_FLAG: u32 = GP_BASE - 0x1e68;
const G_LANDING_SPLINE_B: u32 = GP_BASE + 0x1ce8;
const G_LANDING_SPLINE_A: u32 = GP_BASE + 0x1cec;

/// The rig's virtual methods called by the jump curves (slot = vtable offset / 8): the landed
/// test (`+0x98`), the jump progress (`+0xa8`), the landing progress (`+0x60`) and the air
/// factor (`+0xb8`).
const SLOT_LANDED: u32 = 19;
const SLOT_JUMP_PROGRESS: u32 = 21;
const SLOT_LAND_PROGRESS: u32 = 12;
const SLOT_AIR_FACTOR: u32 = 23;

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

fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

/// A quadword's four words (the typed camera's vector fields).
fn lanes(q: u128) -> [u32; 4] {
    [
        q as u32,
        (q >> 32) as u32,
        (q >> 64) as u32,
        (q >> 96) as u32,
    ]
}

fn q_lanes(v: V4) -> [u32; 4] {
    v.map(|l| l.0)
}

fn lanes_q(bits: [u32; 4]) -> V4 {
    bits.map(VuF32)
}

/// A word of the typed `GameCamera` (a reader never adopts the block).
fn cam_word(c: &mut Cpu, cam: u32, f: impl FnOnce(&GameCamera) -> u32) -> u32 {
    c.read_object::<GameCamera, _>(cam, f)
}

fn cam_f(c: &mut Cpu, cam: u32, f: impl FnOnce(&GameCamera) -> u32) -> FpuF32 {
    FpuF32(cam_word(c, cam, f))
}

fn cam_q(c: &mut Cpu, cam: u32, f: impl FnOnce(&GameCamera) -> [u32; 4]) -> V4 {
    lanes_q(c.read_object::<GameCamera, _>(cam, f))
}

/// A word of the chase algorithm at `algo` (a reader never adopts the block).
fn chase_f(c: &mut Cpu, algo: u32, f: impl FnOnce(&ChaseAlgorithm) -> u32) -> FpuF32 {
    FpuF32(read_chase(c, algo, f))
}

fn chase_q(c: &mut Cpu, algo: u32, f: impl FnOnce(&ChaseAlgorithm) -> [u32; 4]) -> V4 {
    lanes_q(read_chase(c, algo, f))
}

/// The algorithm's rig (`target`: the rider camera target, whose first word is the vtable of the
/// virtual methods called below).
fn chase_target(c: &mut Cpu, algo: u32) -> u32 {
    read_chase(c, algo, |a| a.target)
}

/// The camera's look-at point and eye: the embedded default chase algorithm's `target_pos` and
/// `position` (`cam + 0xe0`, `cam + 0x100`).
fn cam_look_at(c: &mut Cpu, cam: u32) -> V4 {
    chase_q(c, cam + CAM_DEFAULT3, |a| a.target_pos)
}

fn set_cam_look_at(c: &mut Cpu, cam: u32, v: V4) {
    with_chase(c, cam + CAM_DEFAULT3, |a| a.target_pos = q_lanes(v));
}

fn cam_eye(c: &mut Cpu, cam: u32) -> V4 {
    chase_q(c, cam + CAM_DEFAULT3, |a| a.position)
}

fn set_cam_eye(c: &mut Cpu, cam: u32, v: V4) {
    with_chase(c, cam + CAM_DEFAULT3, |a| a.position = q_lanes(v));
}

/// The three controllers (manual, chase, script).
fn cam_controllers(c: &mut Cpu, cam: u32) -> [u32; 3] {
    c.read_object::<GameCamera, _>(cam, |g| {
        [g.manual_controller, g.chase_controller, g.script_controller]
    })
}

/// The game module (`SSXApp + 0x84`).
fn game_module(c: &mut Cpu) -> u32 {
    let app = rd32(c, SSX_APP);
    rd32(c, app + APP_GAME)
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

/// A per-update kept share `k` (`v = k * v + (1 - k) * t`, or `v *= k`) at the game's rate:
/// `k^(60/rate)`, the same share per unit of wall-clock time. Unchanged at 60.
fn keep_per_tick(c: &mut Cpu, k: FpuF32) -> FpuF32 {
    let hz = tick::rate(c);
    if hz == 60 {
        k
    } else {
        FpuF32(f32::from_bits(k.0).powf(60.0 / hz as f32).to_bits())
    }
}

// --- The controller and the camera. -----------------------------------------------------------

/// `void ManualCamController_SelectAlgorithm(CamController* this, int msg)` (0x15cf80): the
/// camera message 0x50 switches the controller to the algorithm at `+0x1c`, 0x51 to the one at
/// `+0x18`; anything else does nothing.
pub fn manual_cam_controller_select_algorithm(c: &mut Cpu, this: u32, msg: u32) -> R<()> {
    let field = match msg {
        0x50 => 0x1c,
        0x51 => 0x18,
        _ => return Ok(()),
    };
    let algorithm = rd32(c, this + field);
    crate::cameracontroller::call_cam_controller_set_algorithm(c, this, algorithm, 0)?;
    Ok(())
}

/// `void GameCamera_ResetAllChaseControllers(void)` (0x15dc18): reset the primary chase
/// controller and, when the camera object holds two or more, the secondary one.
pub fn game_camera_reset_all_chase_controllers(c: &mut Cpu) -> R<()> {
    let game = game_module(c);
    let cameras = c.read_object::<GameModule, _>(game, |g| g.view_man);
    if cameras == 0 {
        return Ok(());
    }
    let first = view_camera(c, cameras, 0);
    let controller = cam_word(c, first, |g| g.chase_controller);
    crate::camera_fields::call_reset_state(c, controller)?;
    if (read_view_man(c, cameras, |v| v.num_players) as i32) >= 2 {
        let second = view_camera(c, cameras, 1);
        let controller = cam_word(c, second, |g| g.chase_controller);
        crate::camera_fields::call_reset_state(c, controller)?;
    }
    Ok(())
}

/// `GameCamera::~GameCamera(this, int flags)` (0x15dd88): install the destroying vtable, clear
/// the three controllers' algorithms, destroy the three controllers (virtual destructor, slot 1
/// of the vtable at `+0x14`, flag 3), destroy the embedded default chase algorithm (`+0xc0`),
/// install the base vtable and free the object when `flags & 1`.
pub fn game_camera_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    wr32(c, this + CAM_VTABLE, CAM_VTABLE_DESTROYING);
    for i in 0..3 {
        let controller = cam_controllers(c, this)[i];
        crate::cameracontroller::call_cam_controller_clear_algorithms(c, controller)?;
    }
    for i in 0..3 {
        let controller = cam_controllers(c, this)[i];
        if controller != 0 {
            gvcall(c, controller, 0x14, 1, &[3])?;
        }
    }
    crate::cameratriggerfactory_7::call_default_3_chase_camera_algorithm_dtor(
        c,
        this + CAM_DEFAULT3,
        2,
    )?;
    wr32(c, this + CAM_VTABLE, CAM_VTABLE_BASE);
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

/// `GameCamera_AvoidCollision(GameCamera* cam)` (0x15ee00): keep the eye out of the world.
///
/// The eye lifted by the collision lift (+0x460) is swept by a vertical segment `+-300 / s` along
/// world up (s: the sine of the eye's elevation seen from the look-at point, at least the
/// constant at `gp - 0x6c58`), pushed 50 to the side of the view (the side opposite the last
/// contact normal +0x470). On a contact at fraction x (hit normal z: up) the lift is corrected
/// with `e = 300/s * |2x - 1|`: by `max(0, 50/s - e)` when the half of the segment and the side
/// agree, else by `e + 50/s` (0 beyond 150); added for up > 0, subtracted otherwise. The eye is
/// then lifted, put back at its distance from the look-at point, and the lift decays by
/// `gp - 0x6c54` (0.97) per update (`0.97^(60/rate)` at another rate).
///
/// With a script camera active (the controller at +0xa8), a segment from 100 above the look-at
/// point to the eye is tested too: on a hit the eye goes back to the last clear one (+0x490) or,
/// when +0x4a4 is set, to 180 above and beside the look-at point; on the first blocked update
/// it moves 50 along the contact normal; when it ends up within 2 of the look-at point or
/// (nearly) straight above it, it is reset to 150 up and 100 to the side. The eye is saved at
/// +0x490 and +0x4a4 cleared. Without a script camera +0x4a0 and +0x4a4 are cleared.
///
/// The segments and contact records the collision world reads and fills are lent guest memory
/// (`lend`, 0x400 bytes at the old offsets: the contact at +0x0, the first segment at +0x110,
/// its end points at +0x100 / +0x1c0; the script camera's segment at +0x1f0, its end points at
/// +0x1c0 / +0x1d0, its contact at +0x2a0).
pub fn game_camera_avoid_collision(c: &mut Cpu, cam: u32) -> R<()> {
    lend(c, 0x400, |c, fb| avoid_collision(c, cam, fb))
}

fn game_world(c: &mut Cpu) -> u32 {
    let game = game_module(c);
    c.read_object::<GameModule, _>(game, |g| g.nash)
}

fn avoid_collision(c: &mut Cpu, cam: u32, fb: u32) -> R<()> {
    let zero = FpuF32::ZERO;
    let one = FpuF32::ONE;
    let half = fc(0.5);
    let world = game_world(c);
    let up = rdq(c, WORLD_UP);

    // The sweep segment's geometry: the sine of the eye's elevation seen from the look-at point.
    let lift = cam_f(c, cam, |g| g.last_ground_move);
    let eye = cam_eye(c, cam);
    let lifted = vadd(eye, vscale(up, vu(lift)));
    let target = cam_look_at(c, cam);
    let d = vsub(target, lifted);
    let mut h = d;
    h[2] = VuF32::ZERO;
    let len = fp(vlength(d));
    let len2 = len * len;
    let hl = fp(vlength(h));
    let hl2 = hl * hl;
    let to_target = vsub(target, eye);
    let root = (hl2 + len2).sqrt();
    // f25: the eye's distance from the look-at point.
    let distance = fp(vlength(to_target));
    let ratio = hl.div(root);
    let lift = cam_f(c, cam, |g| g.last_ground_move);
    let eye = cam_eye(c, cam);
    let centre = vadd(eye, vscale(up, vu(lift)));
    let least = lit(c, 0x6c58);
    let ratio = ratio.max(least);
    let k = one.div(ratio);
    // Half the segment and the 50/s clearance.
    let span = k * fc(300.0);
    let clearance = k * fc(50.0);
    let reach = vscale(up, vu(span));
    let lo = vsub(centre, reach);
    let hi = vadd(centre, reach);

    // The side of the view, towards the last contact normal.
    let side = vcross(d, up);
    let normal = cam_q(c, cam, |g| g.last_ground_normal);
    let facing = fp(vdot(normal, side));
    let sign = if zero.lt(facing) { fc(-1.0) } else { one };
    let push = sign * fc(50.0);
    let side_len = fp(vlength(side));
    let scale = push.div(side_len);
    let side = vscale(side, vu(scale));

    // Build the segment and sweep it.
    wrq(c, fb + 0x100, vadd(hi, side));
    wrq(c, fb + 0x1c0, vadd(lo, side));
    ssx3_game_intersect::riderspheretree_3::call_coll_segment_ctor(
        c,
        fb + 0x110,
        fb + 0x100,
        fb + 0x1c0,
        2,
        half.0,
    )?;
    // The camera's intersect hint, a typed object from its first sweep on.
    let hint = cam + GameCamera::HINT;
    c.object::<IntHint>(hint);
    ssx3_game_intersect::worldsphtree_10::call_nash_find_closest_contact(
        c,
        world,
        fb + 0x110,
        fb,
        hint,
    )?;
    // The contact's fraction along the segment (<= 0: none).
    let fraction = FpuF32(c.f[0]);
    if zero.lt(fraction) {
        // Correct the lift.
        let up_z = rdf(c, fb + 0x18);
        let mut lift = cam_f(c, cam, |g| g.last_ground_move);
        let twice = fraction + fraction;
        if half.lt(fraction) {
            let v = span * (twice - one);
            if zero.lt(up_z) {
                let f = if v.lt(clearance) { clearance - v } else { zero };
                lift = lift + f;
            } else {
                let mut f = v + clearance;
                if fc(150.0).lt(f) {
                    f = zero;
                }
                lift = lift - f;
            }
        } else {
            let v = span * (one - twice);
            if zero.lt(up_z) {
                let mut f = v + clearance;
                if fc(150.0).lt(f) {
                    f = zero;
                }
                lift = lift + f;
            } else {
                let f = if v.lt(clearance) { clearance - v } else { zero };
                lift = lift - f;
            }
        }
        c.object::<GameCamera>(cam).last_ground_move = lift.0;
        let contact_normal = c.bus.read128(fb + 0x10);
        c.object::<GameCamera>(cam).last_ground_normal = lanes(contact_normal);
    }

    // Lift the eye, keep its distance, decay the lift.
    let lift = cam_f(c, cam, |g| g.last_ground_move);
    let eye = cam_eye(c, cam);
    let eye = vadd(eye, vscale(up, vu(lift)));
    set_cam_eye(c, cam, eye);
    let mut keep = lit(c, 0x6c54);
    if tick::rate(c) != 60 {
        keep = keep_per_tick(c, keep);
    }
    let target = cam_look_at(c, cam);
    let eye_to_target = vsub(target, eye);
    let away = fp(vlength(eye_to_target));
    let back = distance.div(away);
    let eye = vsub(target, vscale(eye_to_target, vu(back)));
    let lift = cam_f(c, cam, |g| g.last_ground_move);
    let controller = cam_word(c, cam, |g| g.chase_controller);
    set_cam_eye(c, cam, eye);
    c.object::<GameCamera>(cam).last_ground_move = (lift * keep).0;
    let active = crate::chase_controller::call_is_script_camera_active(c, controller)?;
    if active == 0 {
        let g = c.object::<GameCamera>(cam);
        g.using_safe_position = 0;
        g.safe_position_invalid = 0;
        return Ok(());
    }

    // The script camera's segment, from 100 above the look-at point to the eye.
    let target = cam_look_at(c, cam);
    let eye = cam_eye(c, cam);
    let from = vadd(target, vscale(up, vu(fc(100.0))));
    wrq(c, fb + 0x1c0, from);
    wrq(c, fb + 0x1d0, eye);
    ssx3_game_intersect::riderspheretree_3::call_coll_segment_ctor(
        c,
        fb + 0x1f0,
        fb + 0x1c0,
        fb + 0x1d0,
        2,
        half.0,
    )?;
    let world = game_world(c);
    ssx3_game_intersect::worldsphtree_10::call_nash_find_closest_contact(
        c,
        world,
        fb + 0x1f0,
        fb + 0x2a0,
        0,
    )?;
    let fraction = FpuF32(c.f[0]);
    if !zero.lt(fraction) {
        c.object::<GameCamera>(cam).using_safe_position = 0;
    } else {
        if cam_word(c, cam, |g| g.safe_position_invalid as u32) == 0 {
            // Back to the last clear eye.
            let safe = cam_q(c, cam, |g| g.last_safe_position);
            set_cam_eye(c, cam, safe);
        } else {
            // 180 above and beside the look-at point.
            let above = vadd(target, vscale(up, vu(fc(180.0))));
            let side = rdq(c, WORLD_SIDE);
            let beside = vscale(side, vu(fc(180.0)));
            set_cam_eye(c, cam, vadd(above, beside));
        }
        if cam_word(c, cam, |g| g.using_safe_position as u32) == 0 {
            // The first blocked update: 50 along the contact normal.
            let hit_normal = rdq(c, fb + 0x2b0);
            let nudge = vscale(hit_normal, vu(fc(50.0)));
            let eye = cam_eye(c, cam);
            set_cam_eye(c, cam, vadd(eye, nudge));
        }
        c.object::<GameCamera>(cam).using_safe_position = 1;
        let eye = cam_eye(c, cam);
        let e = vsub(target, eye);
        let e_len = fp(vlength(e));
        let too_close =
            e_len.lt(fc(2.0)) || (FpuF32(e[0].0).abs().lt(one) && FpuF32(e[1].0).abs().lt(one));
        if too_close {
            // 150 up and 100 to the side.
            let above = vadd(target, vscale(up, vu(fc(150.0))));
            let side = rdq(c, WORLD_SIDE);
            let beside = vscale(side, vu(fc(100.0)));
            set_cam_eye(c, cam, vadd(above, beside));
        }
    }
    let eye = q_lanes(cam_eye(c, cam));
    let g = c.object::<GameCamera>(cam);
    g.last_safe_position = eye;
    g.safe_position_invalid = 0;
    Ok(())
}

// --- The rider camera target's getters. -------------------------------------------------------

/// Read a target vector by value when the caller needs no guest buffer. `off` is the vector's
/// offset in the rider (rotation, the matrix rows, the ground normals); another offset halts.
pub(crate) fn target_quad(c: &mut Cpu, target: u32, off: u32) -> Vec4 {
    let rider = target_rider(c, target);
    let q = read_rider(c, rider, |r| match off {
        0x120 => r.rotation,
        0x1a0 => r.matrix[0],
        0x1b0 => r.matrix[1],
        0x1c0 => r.matrix[2],
        0x370 => r.ground_normal,
        0x380 => r.last_ground_normal,
        _ => panic!("target_quad: no rider vector at {off:#x}"),
    });
    Vec4::from_f32s(q)
}

/// Copy the quadword at `*(target + 4) + off` to `out` and return `out`.
fn copy_target_quad(c: &mut Cpu, out: u32, target: u32, off: u32) -> u32 {
    let q = target_quad(c, target, off);
    c.bus.write128(out, q.to_bits());
    out
}

/// `void* RiderCameraTarget_GetOrientation(out, target)` (0x15f598).
pub fn rider_camera_target_get_orientation(c: &mut Cpu, out: u32, target: u32) -> u32 {
    copy_target_quad(c, out, target, 0x120)
}

/// `void* RiderCameraTarget_GetForward(out, target)` (0x15f5f8).
pub fn rider_camera_target_get_forward(c: &mut Cpu, out: u32, target: u32) -> u32 {
    copy_target_quad(c, out, target, 0x1b0)
}

/// `void* RiderCameraTarget_GetSide(out, target)` (0x15f610).
pub fn rider_camera_target_get_side(c: &mut Cpu, out: u32, target: u32) -> u32 {
    copy_target_quad(c, out, target, 0x1a0)
}

/// `void* RiderCameraTarget_GetUp(out, target)` (0x15f628).
pub fn rider_camera_target_get_up(c: &mut Cpu, out: u32, target: u32) -> u32 {
    copy_target_quad(c, out, target, 0x1c0)
}

/// `void* RiderCameraTarget_GetGroundNormal(out, target)` (0x15f650).
pub fn rider_camera_target_get_ground_normal(c: &mut Cpu, out: u32, target: u32) -> u32 {
    copy_target_quad(c, out, target, 0x370)
}

/// `void* RiderCameraTarget_GetPrevGroundNormal(out, target)` (0x15f668).
pub fn rider_camera_target_get_prev_ground_normal(c: &mut Cpu, out: u32, target: u32) -> u32 {
    copy_target_quad(c, out, target, 0x380)
}

/// The rider's surface state (the air predictor, `rider.air_predictor`).
fn target_state(c: &mut Cpu, target: u32) -> u32 {
    let rider = target_rider(c, target);
    read_rider(c, rider, |r| r.air_predictor)
}

/// `float RiderCameraTarget_GetAirTimeRemaining(target)` (0x15f6b0): the `+0x98` timer minus the
/// `+0xa0` limit.
pub fn rider_camera_target_get_air_time_remaining(c: &mut Cpu, target: u32) -> FpuF32 {
    let state = target_state(c, target);
    let (time, limit) = read_air_predictor(c, state, |x| {
        (
            FpuF32::from_f32(x.total_air_time),
            FpuF32::from_f32(x.cur_air_time),
        )
    });
    time - limit
}

/// `float RiderCameraTarget_GetAirTime9cRemaining(target)` (0x15f6c8): the `+0x9c` timer minus
/// the `+0xa0` limit.
pub fn rider_camera_target_get_air_time_9c_remaining(c: &mut Cpu, target: u32) -> FpuF32 {
    let state = target_state(c, target);
    let (time, limit) = read_air_predictor(c, state, |x| {
        (
            FpuF32::from_f32(x.apex_time),
            FpuF32::from_f32(x.cur_air_time),
        )
    });
    time - limit
}

/// `bool RiderCameraTarget_IsLandingPredicted(target)` (0x15f720): the surface state `+0xac` is
/// 1 or 3.
pub fn rider_camera_target_is_landing_predicted(c: &mut Cpu, target: u32) -> bool {
    let state = target_state(c, target);
    let surface = read_air_predictor(c, state, |x| x.sim_state as u32);
    surface == 1 || surface == 3
}

// --- The camera algorithms' constructors. -----------------------------------------------------

/// `void ManualCamAlgoBase_ctor(ManualCamAlgoBase* this)` (0x15f938): install the construction
/// vtable, take the default field of view (`f0` of `CameraAlgorithm_DefaultFov`), set the
/// default 10.0 and the `gp - 0x6c48` constant behind it, the algorithm tag 0x4f and the final
/// vtable, the axis quad (`0x4ff130`) and the zeroed state words. Returns `this`.
pub fn manual_cam_algo_base_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    wr32(c, this + 0x10, 0x0045_bde0);
    call_camera_algorithm_default_fov(c)?;
    let fov = c.f[0];
    let third = lit(c, 0x6c48);
    algorithm_base(c, this, |b| {
        b.fov = fov;
        b.near = fc(10.0).0;
        b.far = third.0;
        b.algorithm_type = 0x4f;
    });
    wr32(c, this + 0x10, 0x0045_bd78);
    wr32(c, this + 0x30, 0);
    wr32(c, this + 0x34, 0);
    let axis = c.bus.read128(MANUAL_AXIS);
    c.bus.write128(this + 0x20, axis);
    Ok(this)
}

/// A camera algorithm constructor: the base constructor, then the algorithm tag (`+0xc`) and
/// the class vtable (`+0x10`). Returns `this`.
fn algorithm_ctor(c: &mut Cpu, this: u32, base: u32, tag: u32, vtable: u32) -> R<u32> {
    gcall(c, base, [this])?;
    algorithm_base(c, this, |b| b.algorithm_type = tag as i32);
    wr32(c, this + 0x10, vtable);
    Ok(this)
}

/// `ManualCamAlgo* ManualCamAlgo_ctor(this)` (0x15fd08): tag 0x51, vtable `D_0045BD10`.
pub fn manual_cam_algo_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    algorithm_ctor(c, this, MANUAL_BASE_CTOR, 0x51, 0x0045_bd10)
}

/// `EditorCamAlgo* EditorCamAlgo_ctor(this)` (0x15ffb0): tag 0x50, vtable `D_0045BCA8`.
pub fn editor_cam_algo_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    algorithm_ctor(c, this, MANUAL_BASE_CTOR, 0x50, 0x0045_bca8)
}

/// `ManualChaseCameraAlgorithm* ctor(this)` (0x160438): tag 0xb, vtable `D_0045BAD0`.
pub fn manual_chase_camera_algorithm_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    algorithm_ctor(c, this, CHASE_ALGORITHM_CTOR, 0xb, 0x0045_bad0)
}

// --- The roll jitterer. -----------------------------------------------------------------------

/// `CameraWobble_UpdateRoll(this, float amount)` (0x160130): store the amount; a zero amount
/// clears the jitter (next, current and timer 0). Otherwise, once the timer has passed the
/// period the current roll becomes the old target and a new random target in [-1, 1) is drawn
/// until it is at least 0.5 away from the old one (the timer restarts at 0); until then the
/// timer grows by `gp - 0x6c20` (1/60, a step at any rate).
pub fn camera_wobble_update_roll(c: &mut Cpu, this: u32, amount: FpuF32) -> R<()> {
    wrf(c, this + WB_AMOUNT, amount);
    if amount.eq_s(FpuF32::ZERO) {
        wr32(c, this + WB_NEXT, 0);
        wr32(c, this + WB_TIMER, 0);
        wr32(c, this + WB_CUR, 0);
        return Ok(());
    }
    let timer = rdf(c, this + WB_TIMER);
    let period = rdf(c, this + WB_PERIOD);
    if period.lt(timer) {
        let cur = rd32(c, this + WB_CUR);
        wr32(c, this + WB_NEXT, cur);
        let half = fc(0.5);
        loop {
            let next = rdf(c, this + WB_NEXT);
            let cur = rdf(c, this + WB_CUR);
            if !(next - cur).abs().lt(half) {
                break;
            }
            let v = gcall(c, RAND, NO_ARGS)?;
            let x = FpuF32((v & 0x7f_ffff) | 0x3f80_0000);
            let r = x - FpuF32::ONE - half;
            wrf(c, this + WB_CUR, r + r);
        }
        wr32(c, this + WB_TIMER, 0);
    } else {
        let step = lit(c, 0x6c20);
        wrf(c, this + WB_TIMER, timer + step);
    }
    Ok(())
}

/// `Math_Cos` / `Math_Sin` of `x`.
fn math(c: &mut Cpu, f: u32, x: FpuF32) -> R<FpuF32> {
    c.f[12] = x.0;
    gcall(c, f, NO_ARGS)?;
    Ok(FpuF32(c.f[0]))
}

/// `Vec4* CameraWobble_GetOffset(out, this, float a, float b)` (0x160228): with no amount
/// (`+0x18`) the zero offset (`0x4ff120`); else the offset in the camera's frame: forward
/// `(cos b cos a, cos b sin a, -sin b)`, right `(sin a, -cos a, 0)`, up = forward x right, the
/// jitter `(right * sx + up * sy) * (amount * 10)` with `k = +0x20 / +0x28`,
/// `sx = k * (+0xc - +0x0)` and `sy = k * (+0x10 - +0x4)`. Returns `out`.
pub fn camera_wobble_get_offset(c: &mut Cpu, out: u32, this: u32, a: FpuF32, b: FpuF32) -> R<u32> {
    let amount = rdf(c, this + 0x18);
    if amount.eq_s(FpuF32::ZERO) {
        let zero = c.bus.read128(WOBBLE_ZERO);
        c.bus.write128(out, zero);
        return Ok(out);
    }
    let cos_b = math(c, MATH_COS, b)?;
    let cos_a = math(c, MATH_COS, a)?;
    let fwd_x = cos_b * cos_a;
    let cos_b = math(c, MATH_COS, b)?;
    let sin_a = math(c, MATH_SIN, a)?;
    let fwd_y = cos_b * sin_a;
    let sin_b = math(c, MATH_SIN, b)?;
    let fwd_z = -sin_b;
    let right_x = math(c, MATH_SIN, a)?;
    let cos_a = math(c, MATH_COS, a)?;
    let right_y = -cos_a;
    let fwd = [vu(fwd_x), vu(fwd_y), vu(fwd_z), VuF32::ZERO];
    let right = [vu(right_x), vu(right_y), VuF32::ZERO, VuF32::ZERO];
    let up = vcross(fwd, right);
    let k = rdf(c, this + 0x20).div(rdf(c, this + 0x28));
    let dx = rdf(c, this + 0xc) - rdf(c, this);
    let dy = rdf(c, this + 0x10) - rdf(c, this + 4);
    let sx_ = k * dx;
    let sy = k * dy;
    let sz = amount * fc(10.0);
    let sum = vadd(vscale(right, vu(sx_)), vscale(up, vu(sy)));
    wrq(c, out, vscale(sum, vu(sz)));
    Ok(out)
}

// --- The chase algorithm's jump and landing curves. -------------------------------------------

/// `cCSICubicSpline_Init(spline, 0xd)`.
fn spline_init(c: &mut Cpu, spline: u32) -> R<()> {
    ssx3_game_bx::cubicspline_3::call_c_csi_cubic_spline_init(c, spline, 0xd)?;
    Ok(())
}

/// `cCSICubicSpline_AddPoint(spline)` with the value in `f12` and the tangent in `f13`.
fn add_point(c: &mut Cpu, spline: u32, x: FpuF32, y: FpuF32) -> R<()> {
    ssx3_game_bx::cubicspline::call_c_csi_cubic_spline_add_point(c, spline, x.0, y.0)?;
    Ok(())
}

/// `cCSICubicSpline_Evaluate(spline)` at `x` (`f12`); its result (`f0`).
fn evaluate(c: &mut Cpu, spline: u32, x: FpuF32) -> R<FpuF32> {
    ssx3_game_bx::cubicspline::call_c_csi_cubic_spline_evaluate(c, spline, x.0)?;
    Ok(FpuF32(c.f[0]))
}

/// The rig's float-returning virtual method `slot`.
fn rig_call(c: &mut Cpu, algo: u32, slot: u32) -> R<FpuF32> {
    let rig = chase_target(c, algo);
    gvcall(c, rig, 0, slot, &NO_ARGS)?;
    Ok(FpuF32(c.f[0]))
}

/// One `AddPoint` with `x` and `y`.
macro_rules! point {
    ($c:expr, $spline:expr, $x:expr, $y:expr) => {{
        let (x, y): (FpuF32, FpuF32) = ($x, $y);
        add_point($c, $spline, x, y)?;
    }};
}

/// The two jump splines (`+0x31c`, `+0x328`) from the scaled time `f26`.
fn build_jump_splines(c: &mut Cpu, algo: u32, f26: FpuF32) -> R<()> {
    let z = FpuF32::ZERO;
    let sa = algo + CA_SPLINE_A;
    let sb = algo + CA_SPLINE_B;
    let f22 = lit(c, 0x6a98);
    spline_init(c, sa)?;
    let f23 = lit(c, 0x6a94);
    let f24 = fc(3.0);
    point!(c, sa, z, z);
    let f25 = lit(c, 0x6a90);
    let f20 = fc(4.0);
    let f21 = fc(1.0);
    point!(c, sa, f22, f26 * lit(c, 0x6a8c));
    point!(c, sa, f23, f26 * lit(c, 0x6a88));
    point!(c, sa, lit(c, 0x6a80), f26 * lit(c, 0x6a84));
    point!(c, sa, lit(c, 0x6a78), f26 * lit(c, 0x6a7c));
    point!(c, sa, lit(c, 0x6a70), f26 * lit(c, 0x6a74));
    point!(c, sa, fc(2.0), f26 * lit(c, 0x6a6c));
    point!(c, sa, lit(c, 0x6a64), f26 * lit(c, 0x6a68));
    point!(c, sa, lit(c, 0x6a5c), f26 * lit(c, 0x6a60));
    point!(c, sa, f24, f26 * lit(c, 0x6a58));
    point!(c, sa, f25, f26 * lit(c, 0x6a54));
    point!(c, sa, lit(c, 0x6a4c), f26 * lit(c, 0x6a50));
    point!(c, sa, f20, f26 * lit(c, 0x6a48));
    // The second (downward) jump spline.
    spline_init(c, sb)?;
    point!(c, sb, z, z);
    point!(c, sb, f22, f26 * lit(c, 0x6a44));
    point!(c, sb, f23, f26 * lit(c, 0x6a40));
    point!(c, sb, f21, f26 * lit(c, 0x6a3c));
    point!(c, sb, lit(c, 0x6a34), f26 * lit(c, 0x6a38));
    point!(c, sb, lit(c, 0x6a2c), f26 * lit(c, 0x6a30));
    point!(c, sb, lit(c, 0x6a24), f26 * lit(c, 0x6a28));
    point!(c, sb, lit(c, 0x6a1c), f26 * lit(c, 0x6a20));
    point!(c, sb, lit(c, 0x6a14), f26 * lit(c, 0x6a18));
    point!(c, sb, f24, f26 * lit(c, 0x6a10));
    point!(c, sb, f25, f26 * lit(c, 0x6a0c));
    point!(c, sb, lit(c, 0x6a04), f26 * lit(c, 0x6a08));
    point!(c, sb, f20, f26 * lit(c, 0x6a00));
    Ok(())
}

/// The two landing splines (`+0x304`, `+0x310`) from the scaled times `f26` (x) and `f25` (y).
fn build_landing_splines(c: &mut Cpu, algo: u32, f26: FpuF32, f25: FpuF32) -> R<()> {
    let z = FpuF32::ZERO;
    let sa = algo + CA_LAND_SPLINE_A;
    let sb = algo + CA_LAND_SPLINE_B;
    spline_init(c, sa)?;
    point!(c, sa, z, z);
    let f24 = f26 * lit(c, 0x69f0);
    point!(c, sa, f24, f25 * lit(c, 0x69ec));
    let f23 = f26 * lit(c, 0x69e8);
    point!(c, sa, f23, f25 * lit(c, 0x69e4));
    point!(c, sa, f26 * lit(c, 0x69e0), f25 * lit(c, 0x69dc));
    point!(c, sa, f26 * lit(c, 0x69d8), f25 * lit(c, 0x69d4));
    point!(c, sa, f26 * lit(c, 0x69d0), f25 * lit(c, 0x69cc));
    point!(c, sa, f26 + f26, f25 * lit(c, 0x69c8));
    point!(c, sa, f26 * lit(c, 0x69c4), f25 * lit(c, 0x69c0));
    point!(c, sa, f26 * lit(c, 0x69bc), f25 * lit(c, 0x69b8));
    let f22 = f26 * fc(3.0);
    point!(c, sa, f22, f25 * lit(c, 0x69b4));
    let f21 = f26 * lit(c, 0x69b0);
    point!(c, sa, f21, f25 * lit(c, 0x69ac));
    point!(c, sa, f26 * lit(c, 0x69a8), f25 * lit(c, 0x69a4));
    let f20 = f26 * fc(4.0);
    point!(c, sa, f20, f25 * lit(c, 0x69a0));
    // The second landing spline.
    spline_init(c, sb)?;
    point!(c, sb, z, z);
    point!(c, sb, f24, f25 * lit(c, 0x699c));
    point!(c, sb, f23, f25 * lit(c, 0x6998));
    point!(c, sb, f26, f25 * lit(c, 0x6994));
    point!(c, sb, f26 * lit(c, 0x6990), f25 * lit(c, 0x698c));
    point!(c, sb, f26 * lit(c, 0x6988), f25 * lit(c, 0x6984));
    point!(c, sb, f26 * lit(c, 0x6980), f25 * lit(c, 0x697c));
    point!(c, sb, f26 * lit(c, 0x6978), f25 * lit(c, 0x6974));
    point!(c, sb, f26 * lit(c, 0x6970), f25 * lit(c, 0x696c));
    point!(c, sb, f22, f25 * lit(c, 0x6968));
    point!(c, sb, f21, f25 * lit(c, 0x6964));
    point!(c, sb, f26 * lit(c, 0x6960), f25 * lit(c, 0x695c));
    point!(c, sb, f20, f25 * lit(c, 0x6958));
    Ok(())
}

/// The timer reached 14: rebuild the two jump splines from the rig's jump progress. `base` is
/// `f14 * f12` (the caller's two factors).
fn rebuild_jump(c: &mut Cpu, algo: u32, base: FpuF32) -> R<()> {
    let start = lit(c, 0x6a9c);
    with_chase(c, algo, |a| a.full_air_cam_time_in_air = start.0);
    let progress = rig_call(c, algo, SLOT_JUMP_PROGRESS)?;
    // The ramp: 0 below 300, 1 from 500, linear in between.
    let ramp = if fc(300.0).le(progress) {
        if progress.le(fc(500.0)) {
            (progress - fc(300.0)).div(fc(200.0))
        } else {
            FpuF32::ONE
        }
    } else {
        FpuF32::ZERO
    };
    // f26: the curve's time scale (its sign decides whether the splines are rebuilt).
    let f26 = base * ramp;
    with_chase(c, algo, |a| a.vertical_jump_factor = ramp.0);
    if !FpuF32::ZERO.lt(f26) {
        return Ok(());
    }
    build_jump_splines(c, algo, f26)?;
    with_chase(c, algo, |a| {
        a.applying_full_air_func = 1;
        a.air_cam_max_time = fc(4.0).0;
        a.air_time_scalar = fc(1.0).0;
        a.air_spline_scalar = fc(1.0).0;
        a.hit_ground_since_air_func = 0;
    });
    Ok(())
}

/// The timer ran out: blend the jump and landing curves. `f29` is the air time of an early
/// landing (0 otherwise), `a14` the caller's `f14`.
fn blend_landing(c: &mut Cpu, algo: u32, a14: FpuF32, f29: FpuF32) -> R<()> {
    let zero = FpuF32::ZERO;
    let one = FpuF32::ONE;
    with_chase(c, algo, |a| a.air_cam_time_in_air = f29.0);
    let f27 = rig_call(c, algo, SLOT_LAND_PROGRESS)?;
    let low = lit(c, 0x69fc);
    let f26 = f27 * fc(0.25);
    // The blend weight of the landing: 0 below `low`, a smoothstep up to `high`, then 1.
    let weight = if low.le(f27) {
        let high = lit(c, 0x69f8);
        if f27.le(high) {
            let s = (f27 - low).div(lit(c, 0x69f4));
            let twice = s + s;
            let s2 = s * s;
            let cubic = twice * s2;
            let smooth = s2 * fc(3.0) - cubic;
            if one.lt(smooth) { one } else { smooth }
        } else {
            one
        }
    } else {
        zero
    };
    let blend = weight * a14;
    let time = chase_f(c, algo, |a| a.vertical_jump_factor);
    let f25 = blend * time;
    if !zero.lt(f25) {
        return Ok(());
    }
    build_landing_splines(c, algo, f26, f25)?;
    with_chase(c, algo, |a| {
        a.applying_air_func = 1;
        a.air_time_scalar = one.0;
        a.air_cam_max_time = f27.0;
        a.air_spline_scalar = one.0;
        a.hit_ground_since_air_func = 0;
    });
    Ok(())
}

/// The takeoff countdown (60 Hz frames) and what it triggers: at 14 the jump splines are
/// rebuilt, at 0 (or when the rig says the rider already landed) the curves are blended.
fn jump_timer(c: &mut Cpu, algo: u32, a12: FpuF32, a14: FpuF32) -> R<()> {
    let timer = algo + CA_TIMER;
    let mut f29 = FpuF32::ZERO;
    let n = read_chase(c, algo, |a| a.air_cam_setup_countdown as u32);
    // It counts 60 Hz frames: at another rate it is taken down only when the algorithm's own
    // 60 Hz clock has a frame due, and the reactions run once, on the tick the value was reached.
    let at_60 = tick::rate(c) == 60;
    let mut moved = at_60 || tick::frame60_due(c, timer, n);
    let mut count = n;
    if moved {
        count = n.wrapping_sub(1);
        tick::frame60_ran(c, timer, count);
    }
    with_chase(c, algo, |a| a.air_cam_setup_countdown = count as i32);
    if (count as i32) > 0 {
        // Still counting: has the rider already landed?
        let rig = chase_target(c, algo);
        let landed = gvcall(c, rig, 0, SLOT_LANDED, &NO_ARGS)?;
        if landed != 0 {
            // The air time `(16 - n) / 60` s: the count is in 60 Hz frames, a frame is 1/60 s
            // whatever the step this `.lit4` entry holds.
            let n = read_chase(c, algo, |a| a.air_cam_setup_countdown as u32);
            let mut step = lit(c, 0x6aa0);
            if tick::rate(c) != 60 {
                step = FpuF32(tick::STEP_60);
            }
            let frames = 0x10u32.wrapping_sub(n);
            with_chase(c, algo, |a| a.air_cam_setup_countdown = 0);
            moved = true;
            tick::frame60_ran(c, timer, 0);
            f29 = FpuF32::from_i32(frames as i32) * step;
        }
    }
    // The jump splines are rebuilt when the timer reaches 14.
    if read_chase(c, algo, |a| a.air_cam_setup_countdown) == 0xe && moved {
        let base = a14 * a12;
        rebuild_jump(c, algo, base)?;
    }
    // The curves are blended when it has run out.
    if read_chase(c, algo, |a| a.air_cam_setup_countdown) == 0 && moved {
        blend_landing(c, algo, a14, f29)?;
    }
    Ok(())
}

/// After a landing the rider's vertical velocity is smoothed towards the curve's: `a15` is the
/// caller's `f15`.
fn fade_vertical(c: &mut Cpu, algo: u32, a15: FpuF32) -> R<()> {
    let one = FpuF32::ONE;
    let t = chase_f(c, algo, |a| a.full_air_cam_time_in_air);
    let from = lit(c, 0x6948);
    // `g`: the normalised time into the current phase.
    let g = if from.le(t) {
        let to = lit(c, 0x6944);
        if t.le(to) { t - from } else { one }
    } else {
        FpuF32::ZERO
    };
    let rest = lit(c, 0x6940);
    let vv = g * a15 + (one - g) * rest;
    with_chase(c, algo, |a| a.air_exit_smoothness = vv.0);
    let air = rig_call(c, algo, SLOT_AIR_FACTOR)?;
    let vv = chase_f(c, algo, |a| a.air_exit_smoothness);
    let half = fc(0.5);
    let lo = lit(c, 0x693c);
    let towards = vv + (one - vv) * half;
    let w = if !lo.le(air) {
        FpuF32::ZERO
    } else {
        let hi = lit(c, 0x6938);
        if !air.le(hi) {
            one
        } else {
            (air - lo).div(lit(c, 0x6934))
        }
    };
    let vv = chase_f(c, algo, |a| a.air_exit_smoothness);
    let blended = w * towards + (one - w) * vv;
    with_chase(c, algo, |a| a.air_exit_smoothness = blended.0);
    Ok(())
}

/// `void ChaseCameraAlgorithm_ApplyJumpCurves(algo, info, f12, f13, f14, f15)` (0x1635f8): one
/// frame of the chase camera's jump/landing curve blend.
///
/// While the set-up is valid (`info + 0x60`) and the camera is not airborne the takeoff
/// countdown (+0x2c4) is taken down (60 Hz frames), the jump splines are rebuilt at 14 and the
/// jump and landing curves blended when it runs out. While the jump curves are ready their
/// offsets are evaluated; while they apply, the landing curves are blended in; an invalid
/// set-up ends the jump (landing) and smooths the vertical velocity. The eye (`+0x20`) and
/// look-at point (`+0x40`) are then moved along world up by the curves' offsets, the camera
/// updated and the look-at point put back at the old distance (at least 50) from the eye.
///
/// The caller's `f13` divides the jump blend into the blend weight the movement uses. `f12` and
/// `f13` are set where the old body set them (the boundary oracle compares them at each call).
pub fn chase_camera_algorithm_apply_jump_curves(
    c: &mut Cpu,
    algo: u32,
    info: u32,
    a12: FpuF32,
    a13: FpuF32,
    a14: FpuF32,
    a15: FpuF32,
) -> R<()> {
    let zero = FpuF32::ZERO;
    let one = FpuF32::ONE;
    let (pos, vel) = read_chase(c, algo, |a| (lanes_q(a.target_pos), lanes_q(a.position)));
    // f30: the distance between the eye and the look-at point.
    let f30 = fp(vlength(vsub(pos, vel)));
    let info_set = rd32(c, info + INFO_SET) != 0;
    if info_set && read_chase(c, algo, |a| a.doing_half_pipe_cam) == 0 {
        jump_timer(c, algo, a12, a14)?;
    }

    // Evaluate the jump curves: the up curve, then the down curve scaled by the landing blend.
    let ready = read_chase(c, algo, |a| a.applying_full_air_func);
    if ready != 0 {
        let t = chase_f(c, algo, |a| a.full_air_cam_time_in_air);
        let limit = lit(c, 0x6954);
        let four = fc(4.0);
        let t = if limit.le(t) {
            four
        } else {
            (t + lit(c, 0x6950)).min(four)
        };
        with_chase(c, algo, |a| a.full_air_cam_time_in_air = t.0);
        let scale = chase_f(c, algo, |a| a.air_time_scalar);
        let t = chase_f(c, algo, |a| a.full_air_cam_time_in_air);
        let down = evaluate(c, algo + CA_SPLINE_B, scale * t)?;
        let scale = chase_f(c, algo, |a| a.air_time_scalar);
        let t = chase_f(c, algo, |a| a.full_air_cam_time_in_air);
        let land = chase_f(c, algo, |a| a.air_spline_scalar);
        let up = evaluate(c, algo + CA_SPLINE_A, scale * t)?;
        let land_y = land * down;
        let land = chase_f(c, algo, |a| a.air_spline_scalar);
        with_chase(c, algo, |a| {
            a.last_full_air_position_delta = land_y.0;
            a.last_full_air_target_delta = (land * up).0;
        });
    }

    // The landing dip: blend the landing splines toward the target.
    let applying = read_chase(c, algo, |a| a.applying_air_func);
    if applying == 0 {
        wr32(c, G_LANDING_FLAG, 0);
        wr32(c, G_LANDING_SPLINE_B, 0);
        wr32(c, G_LANDING_SPLINE_A, 0);
    } else {
        let amplitude = chase_f(c, algo, |a| a.air_cam_max_time);
        let step = lit(c, 0x694c);
        let blend = chase_f(c, algo, |a| a.air_cam_time_in_air);
        let advanced = if (amplitude - step).le(blend) {
            amplitude
        } else {
            (blend + step).min(amplitude)
        };
        with_chase(c, algo, |a| a.air_cam_time_in_air = advanced.0);
        let spline_b = algo + CA_LAND_SPLINE_B;
        let spline_a = algo + CA_LAND_SPLINE_A;
        let scale = chase_f(c, algo, |a| a.air_time_scalar);
        let blend = chase_f(c, algo, |a| a.air_cam_time_in_air);
        let down = evaluate(c, spline_b, scale * blend)?;
        let scale = chase_f(c, algo, |a| a.air_time_scalar);
        let blend = chase_f(c, algo, |a| a.air_cam_time_in_air);
        let land = chase_f(c, algo, |a| a.air_spline_scalar);
        let up = evaluate(c, spline_a, scale * blend)?;
        let jump_y = land * down;
        let land = chase_f(c, algo, |a| a.air_spline_scalar);
        with_chase(c, algo, |a| {
            a.last_air_position_delta = jump_y.0;
            a.last_air_target_delta = (land * up).0;
        });
        wr32(c, G_LANDING_FLAG, 1);
        wr32(c, G_LANDING_SPLINE_B, spline_b);
        wr32(c, G_LANDING_SPLINE_A, spline_a);
    }

    // Fade the jump/landing state out when the set-up is invalid.
    if rd32(c, info + INFO_SET) == 0 {
        if read_chase(c, algo, |a| a.hit_ground_since_air_func) == 0 {
            fade_vertical(c, algo, a15)?;
        }
        with_chase(c, algo, |a| {
            a.applying_air_func = 0;
            a.hit_ground_since_air_func = 1;
            a.applying_full_air_func = 0;
        });
    }

    // Scale the carried velocities by the vertical blend.
    if read_chase(c, algo, |a| a.hit_ground_since_air_func) != 0 {
        let mut k = chase_f(c, algo, |a| a.air_exit_smoothness);
        // After landing the four curve offsets shrink by this factor per update: at another
        // rate by `k^(60/rate)` (a factor of 0 or below is kept). Unchanged at 60.
        if tick::rate(c) != 60 && k.to_f32() > 0.0 {
            k = keep_per_tick(c, k);
        }
        with_chase(c, algo, |a| {
            a.last_air_target_delta = (FpuF32(a.last_air_target_delta) * k).0;
            a.last_air_position_delta = (FpuF32(a.last_air_position_delta) * k).0;
            a.last_full_air_target_delta = (FpuF32(a.last_full_air_target_delta) * k).0;
            a.last_full_air_position_delta = (FpuF32(a.last_full_air_position_delta) * k).0;
        });
    }

    // f13: the jump blend over the caller's `f13`, at most 1 (0 while nothing applies).
    let f13 = if read_chase(c, algo, |a| a.applying_air_func) == 0 {
        zero
    } else {
        chase_f(c, algo, |a| a.air_cam_time_in_air)
            .div(a13)
            .min(one)
    };
    c.f[13] = f13.0;

    // Move the eye and look-at points along the curve, then update the camera's placement.
    let world_up = rdq(c, WORLD_UP);
    let (eye, look) = read_chase(c, algo, |a| (lanes_q(a.target_pos), lanes_q(a.position)));
    let diff = vsub(eye, look);
    let k1 = lit(c, 0x6930);
    let land_x = chase_f(c, algo, |a| a.last_full_air_target_delta);
    let distance = fp(vlength(diff));
    let f3 = one - f13;
    let jump_x = chase_f(c, algo, |a| a.last_air_target_delta);
    let jump_y = chase_f(c, algo, |a| a.last_air_position_delta);
    let land_y = chase_f(c, algo, |a| a.last_full_air_position_delta);
    let f2 = distance * k1;
    let f4 = f3 * (f2 * land_x);
    let f0 = f13 * (f2 * jump_x) + f4;
    let f2b = f2 * land_y;
    let f1 = f13 * (f2 * jump_y) + f3 * f2b;
    let step = vscale(world_up, vu(f0));
    let eye = vadd(chase_q(c, algo, |a| a.target_pos), step);
    with_chase(c, algo, |a| a.target_pos = q_lanes(eye));
    let step = vscale(world_up, vu(f1));
    let look = vadd(chase_q(c, algo, |a| a.position), step);
    with_chase(c, algo, |a| a.position = q_lanes(look));
    crate::chase_view::call_check_distance(c, algo)?;
    let (eye, look) = read_chase(c, algo, |a| (lanes_q(a.target_pos), lanes_q(a.position)));
    let diff = vsub(eye, look);
    // The eye keeps at least 50 from the target: a distance, not a step.
    let wanted = f30.max(fc(50.0));
    let now = fp(vlength(diff));
    let back = wanted.div(now);
    let eye = chase_q(c, algo, |a| a.target_pos);
    let look = vsub(eye, vscale(diff, vu(back)));
    with_chase(c, algo, |a| a.position = q_lanes(look));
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

fn a_manual_cam_controller_select_algorithm(c: &mut Cpu) {
    adapt(c, e_manual_cam_controller_select_algorithm)
}

fn e_manual_cam_controller_select_algorithm(c: &mut Cpu, a: &Args) -> Done {
    manual_cam_controller_select_algorithm(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_game_camera_reset_all_chase_controllers(c: &mut Cpu) {
    adapt(c, e_game_camera_reset_all_chase_controllers)
}

fn e_game_camera_reset_all_chase_controllers(c: &mut Cpu, _: &Args) -> Done {
    game_camera_reset_all_chase_controllers(c)?;
    Ok(Out::VOID)
}

fn a_game_camera_dtor(c: &mut Cpu) {
    adapt(c, e_game_camera_dtor)
}

fn e_game_camera_dtor(c: &mut Cpu, a: &Args) -> Done {
    game_camera_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_game_camera_avoid_collision(c: &mut Cpu) {
    adapt(c, e_game_camera_avoid_collision)
}

fn e_game_camera_avoid_collision(c: &mut Cpu, a: &Args) -> Done {
    game_camera_avoid_collision(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_chase_camera_algorithm_apply_jump_curves(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (f12, f13, f14, f15) = (farg(c, 0), farg(c, 1), farg(c, 2), farg(c, 3));
    let r = chase_camera_algorithm_apply_jump_curves(c, arg(c, 0), arg(c, 1), f12, f13, f14, f15);
    done_void(c, ra, r);
}

fn a_rider_camera_target_get_orientation(c: &mut Cpu) {
    adapt(c, e_rider_camera_target_get_orientation)
}

fn e_rider_camera_target_get_orientation(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_camera_target_get_orientation(
        c,
        a.w(0),
        a.w(1),
    )))
}

fn a_rider_camera_target_get_forward(c: &mut Cpu) {
    adapt(c, e_rider_camera_target_get_forward)
}

fn e_rider_camera_target_get_forward(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_camera_target_get_forward(
        c,
        a.w(0),
        a.w(1),
    )))
}

fn a_rider_camera_target_get_side(c: &mut Cpu) {
    adapt(c, e_rider_camera_target_get_side)
}

fn e_rider_camera_target_get_side(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_camera_target_get_side(c, a.w(0), a.w(1))))
}

fn a_rider_camera_target_get_up(c: &mut Cpu) {
    adapt(c, e_rider_camera_target_get_up)
}

fn e_rider_camera_target_get_up(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_camera_target_get_up(c, a.w(0), a.w(1))))
}

fn a_rider_camera_target_get_ground_normal(c: &mut Cpu) {
    adapt(c, e_rider_camera_target_get_ground_normal)
}

fn e_rider_camera_target_get_ground_normal(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_camera_target_get_ground_normal(
        c,
        a.w(0),
        a.w(1),
    )))
}

fn a_rider_camera_target_get_prev_ground_normal(c: &mut Cpu) {
    adapt(c, e_rider_camera_target_get_prev_ground_normal)
}

fn e_rider_camera_target_get_prev_ground_normal(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_camera_target_get_prev_ground_normal(
        c,
        a.w(0),
        a.w(1),
    )))
}

fn a_rider_camera_target_get_air_time_remaining(c: &mut Cpu) {
    adapt(c, e_rider_camera_target_get_air_time_remaining)
}

fn e_rider_camera_target_get_air_time_remaining(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(rider_camera_target_get_air_time_remaining(
        c,
        a.w(0),
    )))
}

fn a_rider_camera_target_get_air_time_9c_remaining(c: &mut Cpu) {
    adapt(c, e_rider_camera_target_get_air_time_9c_remaining)
}

fn e_rider_camera_target_get_air_time_9c_remaining(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(rider_camera_target_get_air_time_9c_remaining(
        c,
        a.w(0),
    )))
}

fn a_rider_camera_target_is_landing_predicted(c: &mut Cpu) {
    adapt(c, e_rider_camera_target_is_landing_predicted)
}

fn e_rider_camera_target_is_landing_predicted(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        rider_camera_target_is_landing_predicted(c, a.w(0)) as u32,
    ))
}

fn a_manual_cam_algo_base_ctor(c: &mut Cpu) {
    adapt(c, e_manual_cam_algo_base_ctor)
}

fn e_manual_cam_algo_base_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(manual_cam_algo_base_ctor(c, a.w(0))?))
}

fn a_manual_cam_algo_ctor(c: &mut Cpu) {
    adapt(c, e_manual_cam_algo_ctor)
}

fn e_manual_cam_algo_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(manual_cam_algo_ctor(c, a.w(0))?))
}

fn a_editor_cam_algo_ctor(c: &mut Cpu) {
    adapt(c, e_editor_cam_algo_ctor)
}

fn e_editor_cam_algo_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(editor_cam_algo_ctor(c, a.w(0))?))
}

fn a_manual_chase_camera_algorithm_ctor(c: &mut Cpu) {
    adapt(c, e_manual_chase_camera_algorithm_ctor)
}

fn e_manual_chase_camera_algorithm_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(manual_chase_camera_algorithm_ctor(c, a.w(0))?))
}

fn a_camera_wobble_update_roll(c: &mut Cpu) {
    adapt(c, e_camera_wobble_update_roll)
}

fn e_camera_wobble_update_roll(c: &mut Cpu, a: &Args) -> Done {
    let amount = a.f(0);
    camera_wobble_update_roll(c, a.w(0), amount)?;
    Ok(Out::VOID)
}

fn a_camera_wobble_get_offset(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (a, b) = (farg(c, 0), farg(c, 1));
    let r = camera_wobble_get_offset(c, arg(c, 0), arg(c, 1), a, b);
    done(c, ra, r);
}

// --- List n6-camera-camera-2: the chase algorithms' constructors and rider resets, the relative
// chase update, and the chase controller. ---------------------------------------------------------

/// `ChaseCameraAlgorithm_GatherRiderState(this, info)` (f12..f19 tuning) and the base destructor
/// `ChaseCameraAlgorithm_dtor(this, flags)`.
const GATHER_RIDER_STATE: u32 = 0x0016_2568;
/// `GameCamera_SetCollisionFlag4a4()`.
const SET_COLLISION_FLAG: u32 = 0x0015_dac0;
/// `Rider_GetMainState(rider)`.
const RIDER_MAIN_STATE: u32 = 0x0011_fe98;

/// The table of the default algorithm of each controller index (`gp + 0x1ce0`).
const GP_ALGORITHMS: u32 = GP_BASE + 0x1ce0;

/// `ChaseCamController` fields: the flags (bit 0 replay, 1 script override, 2 spoke mode), the
/// object (`+0x20`), the list of algorithms (`+0x8`), the default / current / saved algorithms.
const CC_FLAGS: u32 = 0x30;
const CC_TARGET: u32 = 0x20;
const CC_LIST: u32 = 0x8;
const CC_BLEND_WEIGHT: u32 = 0x18;
const CC_DEFAULT: u32 = 0x24;
const CC_SAVED: u32 = 0x28;
const CC_MODE: u32 = 0x2c;
const CC_VTABLE: u32 = 0x14;
/// The controller's vtable `D_0045B908`.
const CC_VTABLE_CHASE: u32 = 0x0045_b908;

/// `RelativeChaseCameraAlgorithm` fields.
const RC_ORBIT_ANGLE: u32 = 0x390;
const RC_INITIALIZED: u32 = 0x394;
const RC_PREV_EYE_OFFSET: u32 = 0x3a0;
const RC_PREV_FOCUS: u32 = 0x3b0;
/// The gathered state's travel direction (`vec4`).
const INFO_DIRECTION: u32 = 0x20;

/// A camera blend rate authored as a per-60-Hz-tick step, as the step per tick at the game's
/// rate: `60 / rate` (exactly the authored value at 60). A rate of 1.0 ("instant") is left alone.
fn blend_rate_60(c: &mut Cpu, raw: FpuF32) -> FpuF32 {
    let r = tick::rate(c);
    if r == 60 || raw == FpuF32::ONE {
        raw
    } else {
        raw * FpuF32::from_f32(60.0f32 / r as f32)
    }
}

/// `MatrixChaseCameraAlgorithm* ctor(this)` (0x160760): the chase algorithm base, tag 0x29,
/// vtable `D_0045BA58` and the reset flag (`+0x390`) cleared. Returns `this`.
pub fn matrix_chase_camera_algorithm_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    crate::cameratriggerfactory::call_chase_camera_algorithm_ctor(c, this)?;
    with_chase(c, this, |a| a.algorithm_type = 0x29);
    wr32(c, this + 0x10, 0x0045_ba58);
    wr32(c, this + 0x390, 0);
    Ok(this)
}

/// `IdleChaseCameraAlgorithm* ctor(this)` (0x1616a8): tag 7, vtable `D_0045BB48`.
pub fn idle_chase_camera_algorithm_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    algorithm_ctor(c, this, CHASE_ALGORITHM_CTOR, 0x7, 0x0045_bb48)
}

/// `RelativeChaseCameraAlgorithm* ctor(this, float tuning)` (0x160b70): the chase algorithm
/// base, `+0x390 = tuning` (the orbit angle), the vtable `D_0045B9E0` and `+0x394 = 0` (no
/// history yet). Returns `this`.
pub fn relative_chase_camera_algorithm_ctor(c: &mut Cpu, this: u32, tuning: FpuF32) -> R<u32> {
    crate::cameratriggerfactory::call_chase_camera_algorithm_ctor(c, this)?;
    wrf(c, this + RC_ORBIT_ANGLE, tuning);
    wr32(c, this + 0x10, 0x0045_b9e0);
    wr32(c, this + RC_INITIALIZED, 0);
    Ok(this)
}

/// The test the three `*_ResetForRider` share: whether the camera target's rider (virtual
/// method 7 of the object at `+0x6c0` of the target's owner) is `id`.
fn rider_matches(c: &mut Cpu, this: u32, id: u32) -> R<bool> {
    let target = chase_target(c, this);
    let owner = target_rider(c, target);
    let rider = gvcall(c, owner + 0x6c0, 0, 7, &NO_ARGS)?;
    Ok(rider == id)
}

/// `MatrixChaseCameraAlgorithm_ResetForRider(this, id)` (0x160ae8) and
/// `RelativeChaseCameraAlgorithm_ResetForRider(this, id)` (0x160fd0): when the camera's rider is
/// `id`, reset the chase algorithm for it, initialise it with 100.0 / 100.0 (`f12`, `f13`) and,
/// for the relative one, drop its history (`+0x394 = 0`), then notify the algorithm (virtual
/// method 5 of its own vtable).
fn chase_reset_for_rider(c: &mut Cpu, this: u32, id: u32, relative: bool) -> R<()> {
    if !rider_matches(c, this, id)? {
        return Ok(());
    }
    call_chase_camera_algorithm_reset_for_rider(c, this, id)?;
    crate::chase_view::call_init_from_rider(c, this, 0x42c8_0000, 0x42c8_0000)?;
    if relative {
        wr32(c, this + RC_INITIALIZED, 0);
    }
    gvcall(c, this, 0x10, 5, &NO_ARGS)?;
    Ok(())
}

pub fn matrix_chase_camera_algorithm_reset_for_rider(c: &mut Cpu, this: u32, id: u32) -> R<()> {
    chase_reset_for_rider(c, this, id, false)
}

pub fn relative_chase_camera_algorithm_reset_for_rider(c: &mut Cpu, this: u32, id: u32) -> R<()> {
    chase_reset_for_rider(c, this, id, true)
}

/// `SplineCameraAlgorithm_ResetForRider(this, id)` (0x161630): when the camera's rider is `id`,
/// reset the chase algorithm for it and notify the algorithm (virtual method 5).
pub fn spline_camera_algorithm_reset_for_rider(c: &mut Cpu, this: u32, id: u32) -> R<()> {
    if !rider_matches(c, this, id)? {
        return Ok(());
    }
    call_chase_camera_algorithm_reset_for_rider(c, this, id)?;
    gvcall(c, this, 0x10, 5, &NO_ARGS)?;
    Ok(())
}

/// `SplineCameraAlgorithm_dtor(this, flags)` (0x161370): the base vtable `D_0045B968`, the three
/// spline segments (`+0x3a8`, `+0x39c`, `+0x390`) destroyed, then the chase algorithm base.
pub fn spline_camera_algorithm_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    wr32(c, this + 0x10, 0x0045_b968);
    for off in [0x3a8, 0x39c, 0x390] {
        ssx3_game_bx::cubicspline_7::call_ccsi_cubic_spline_dtor(c, this + off, 2)?;
    }
    call_chase_camera_algorithm_dtor(c, this, flags)?;
    Ok(())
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

/// `void RelativeChaseCameraAlgorithm_Update(this)` (0x160bf8): build a horizontal frame from
/// the gathered rider velocity (`GatherRiderState`, tuning constants in `f12..f19`), falling back
/// to the rig's forward vector and then to the world side vector when both horizontal components
/// are below `gp - 0x6b8c`. The frame is the normalised direction (z cleared) and its
/// perpendicular (world up x direction, normalised). The focus is the rig's focus (plus a zero
/// lift), blended with the previous focus (`gp - 0x6b88` / `gp - 0x6b84`) once there is a history
/// (`+0x394`); the eye is on the orbit (`cos`, `sin` of the angle at `+0x390` times the radius
/// `gp - 0x6b80`) in that frame, `gp - 0x6b7c` above the focus; its offset from the focus is
/// blended against the previous offset (`gp - 0x6b78` / `gp - 0x6b74`, the rate-converted shares)
/// once there is a history. The first update only records both histories.
///
/// The gathered state (`info`, 0x68 bytes, its direction at `+0x20`) and the two rig outputs
/// are lent guest memory the register-level callees fill, each read back once.
pub fn relative_chase_camera_algorithm_update(c: &mut Cpu, this: u32) -> R<()> {
    // The tuning constants of `GatherRiderState`.
    for (reg, off) in [
        (12, 0x6bac),
        (13, 0x6ba8),
        (14, 0x6ba4),
        (15, 0x6ba0),
        (16, 0x6b9c),
        (17, 0x6b98),
        (18, 0x6b94),
        (19, 0x6b90),
    ] {
        c.f[reg] = lit(c, off).0;
    }
    let gathered = lend(c, 0x70, |c, info| -> R<V4> {
        gcall(c, GATHER_RIDER_STATE, [this, info])?;
        Ok(rdq(c, info + INFO_DIRECTION))
    })?;

    // The horizontal direction: the gathered one when it is long enough, else the rig's forward
    // vector, else the world side vector.
    let min = lit(c, 0x6b8c);
    let abs = |v: VuF32| FpuF32(v.0).abs();
    let moving = min.lt(abs(gathered[0])) || min.lt(abs(gathered[1]));
    let mut dir = if moving {
        gathered
    } else {
        let rig = chase_target(c, this);
        let forward = rig_quad(c, rig, 0x20)?;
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

    // The focus: the rig's, plus a zero lift (up * 0), blended with the previous one.
    let rig = chase_target(c, this);
    let rig_focus = rig_quad(c, rig, 8)?;
    let mut focus = vadd(rig_focus, vscale(up, VuF32::ZERO));
    with_chase(c, this, |a| a.target_pos = q_lanes(focus));
    if rd32(c, this + RC_INITIALIZED) != 0 {
        let retained = lit(c, 0x6b88);
        let previous = vscale(rdq(c, this + RC_PREV_FOCUS), vu(retained));
        let incoming = lit(c, 0x6b84);
        let current = vscale(chase_q(c, this, |a| a.target_pos), vu(incoming));
        focus = vadd(previous, current);
        with_chase(c, this, |a| a.target_pos = q_lanes(focus));
    }
    wrq(c, this + RC_PREV_FOCUS, focus);

    // The eye on the orbit in the horizontal frame.
    let angle = rd32(c, this + RC_ORBIT_ANGLE);
    let radius = lit(c, 0x6b80);
    let cos = math(c, MATH_COS, FpuF32(angle))?;
    let along = vscale(dir, vu(cos * radius));
    let moved = vadd(chase_q(c, this, |a| a.target_pos), along);
    let angle = rd32(c, this + RC_ORBIT_ANGLE);
    let sin = math(c, MATH_SIN, FpuF32(angle))?;
    let across = vscale(side, vu(sin * radius));
    let on_orbit = vadd(moved, across);
    let height = lit(c, 0x6b7c);
    let eye = vadd(on_orbit, vscale(up, vu(height)));
    with_chase(c, this, |a| a.position = q_lanes(eye));
    if rd32(c, this + RC_INITIALIZED) != 0 {
        let focus = chase_q(c, this, |a| a.target_pos);
        let offset = vsub(focus, chase_q(c, this, |a| a.position));
        let retained = lit(c, 0x6b78);
        let incoming = lit(c, 0x6b74);
        let previous = vscale(rdq(c, this + RC_PREV_EYE_OFFSET), vu(retained));
        let blended = vadd(previous, vscale(offset, vu(incoming)));
        let eye = vsub(focus, blended);
        with_chase(c, this, |a| a.position = q_lanes(eye));
    }
    let offset = vsub(
        chase_q(c, this, |a| a.target_pos),
        chase_q(c, this, |a| a.position),
    );
    wr32(c, this + RC_INITIALIZED, 1);
    wrq(c, this + RC_PREV_EYE_OFFSET, offset);
    Ok(())
}

/// `void ChaseCamController_InitState(this, int index)` (0x161950): clear the mode flags (bits
/// 0 to 2 of `+0x30`), the three algorithm words (`+0x1c`, `+0x28`, `+0x2c`) to 0x3d, the
/// counters (`+0x34`, `+0x38`, `+0x3c`, `+0x40`) and take the default algorithm of `index` from
/// the table at `gp + 0x1ce0`.
pub fn chase_cam_controller_init_state(c: &mut Cpu, this: u32, index: u32) {
    let flags = rd32(c, this + CC_FLAGS);
    wr32(c, this + 0x1c, 0x3d);
    wr32(c, this + 0x38, 0);
    wr32(c, this + CC_FLAGS, flags & !7);
    wr32(c, this + 0x3c, 0);
    wr32(c, this + 0x40, 0);
    wr32(c, this + CC_MODE, 0x3d);
    let algorithm = rd32(c, GP_ALGORITHMS.wrapping_add(index << 2));
    wr32(c, this + CC_SAVED, 0x3d);
    wr32(c, this + CC_DEFAULT, algorithm);
    wr32(c, this + 0x34, 0);
}

/// `ChaseCamController* ChaseCamController_ctor(this, a1, a2)` (0x1619a8): the base controller
/// constructor with `a2`, no object, count 2, enable 1, the vtable `D_0045B908` and
/// `InitState(this, a1)`. Returns `this`.
pub fn chase_cam_controller_ctor(c: &mut Cpu, this: u32, a1: u32, a2: u32) -> R<u32> {
    crate::cameracontroller::call_cam_controller_ctor(c, this, a2)?;
    wr32(c, this + CC_TARGET, 0);
    wr32(c, this + CC_VTABLE, CC_VTABLE_CHASE);
    wr32(c, this, 2);
    wr32(c, this + 4, 1);
    call_chase_cam_controller_init_state(c, this, a1)?;
    Ok(this)
}

/// `void ChaseCamController_dtor(this, flags)` (0x161a10): the chase vtable, the object at
/// `+0x20` released, then the base destructor.
pub fn chase_cam_controller_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    wr32(c, this + CC_VTABLE, CC_VTABLE_CHASE);
    let object = rd32(c, this + CC_TARGET);
    ssx3_game_mem::delete::call_builtin_delete_a(c, object)?;
    crate::cameracontroller::call_cam_controller_dtor(c, this, flags)?;
    Ok(())
}

/// `void ChaseCamController_SetTarget(this, p)` (0x161a60): delete the previous object (when
/// there is one) and install `p`.
pub fn chase_cam_controller_set_target(c: &mut Cpu, this: u32, p: u32) -> R<()> {
    let old = rd32(c, this + CC_TARGET);
    if old != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, old)?;
    }
    wr32(c, this + CC_TARGET, p);
    Ok(())
}

/// `void ChaseCamController_PushAlgorithm(this, algorithm, float weight)` (0x161e58): remember
/// the algorithm's blend weight (`+0xc`) at `+0x18`. With a non-empty list (`list + 4`) a weight
/// of exactly 1.0 clears it first and the algorithm is pushed with `weight`; with an empty one
/// it is pushed with weight 1.0.
pub fn chase_cam_controller_push_algorithm(
    c: &mut Cpu,
    this: u32,
    algorithm: u32,
    weight: FpuF32,
) -> R<()> {
    let blend = read_algorithm_base(c, algorithm, |b| b.algorithm_type as u32);
    let list = rd32(c, this + CC_LIST);
    wr32(c, this + CC_BLEND_WEIGHT, blend);
    if rd32(c, list + 4) != 0 {
        if weight.eq_s(FpuF32::ONE) {
            crate::cameraalgolist::call_algorithm_list_clear(c, list)?;
        }
        let list = rd32(c, this + CC_LIST);
        crate::cameraalgolist::call_algorithm_list_push(c, list, algorithm, 1, weight.0)?;
    } else {
        crate::cameraalgolist::call_algorithm_list_push(c, list, algorithm, 1, FpuF32::ONE.0)?;
    }
    Ok(())
}

/// `void ChaseCamController_SetDefaultAlgorithm(this, algorithm)` (0x161ef0): publish the default
/// algorithm (`+0x24`, and in the table at `gp + 0x1ce0` under the owner's index at `+0x870`) and
/// apply it at once unless a blend is running (flags bits 0 to 2).
pub fn chase_cam_controller_set_default_algorithm(c: &mut Cpu, this: u32, algorithm: u32) -> R<()> {
    wr32(c, this + CC_DEFAULT, algorithm);
    let object = rd32(c, this + CC_TARGET);
    let owner = target_rider(c, object);
    let index = read_rider(c, owner, |r| r.view_index) as u32;
    wr32(c, GP_ALGORITHMS.wrapping_add(index << 2), algorithm);
    if rd32(c, this + CC_FLAGS) & 7 == 0 {
        crate::cameracontroller::call_chase_cam_controller_set_algorithm_immediate(
            c, this, algorithm, 0,
        )?;
    }
    Ok(())
}

/// `void ChaseCamController_BeginScriptCamera(this, int state)` (0x161fa0): set the override flag
/// (bit 1) and install the algorithm of `state` at once. State 0x4c takes the default algorithm
/// (`+0x24`); 0x5d the saved one (`+0x28`, with `+0x34`) when the replay flag (bit 0) is set,
/// else 0x42 in spoke mode (bit 2) or the default; any other state itself. `+0x2c` keeps the
/// state (the default algorithm for 0x4c).
pub fn chase_cam_controller_begin_script_camera(c: &mut Cpu, this: u32, state: u32) -> R<()> {
    let flags = rd32(c, this + CC_FLAGS) | 2;
    wr32(c, this + CC_FLAGS, flags);
    let mode = if state == 0x4c {
        let default = rd32(c, this + CC_DEFAULT);
        crate::cameracontroller::call_chase_cam_controller_set_algorithm_immediate(
            c, this, default, 0,
        )?;
        default
    } else if state == 0x5d {
        if flags & 1 != 0 {
            let saved = rd32(c, this + CC_SAVED);
            let extra = rd32(c, this + 0x34);
            crate::cameracontroller::call_chase_cam_controller_set_algorithm_immediate(
                c, this, saved, extra,
            )?;
        } else {
            let algorithm = if flags & 4 != 0 {
                0x42
            } else {
                rd32(c, this + CC_DEFAULT)
            };
            crate::cameracontroller::call_chase_cam_controller_set_algorithm_immediate(
                c, this, algorithm, 0,
            )?;
        }
        state
    } else {
        crate::cameracontroller::call_chase_cam_controller_set_algorithm_immediate(
            c, this, state, 0,
        )?;
        state
    };
    wr32(c, this + CC_MODE, mode);
    Ok(())
}

/// `void ChaseCamController_ClearOverride(this)` (0x1620d0): clear bit 0 of the flags (`+0x30`),
/// take the mode (`+0x2c`; the default algorithm when it is 0x5d), reset the collision flag and
/// blend to the mode with step 1.0.
pub fn chase_cam_controller_clear_override(c: &mut Cpu, this: u32) -> R<()> {
    let flags = rd32(c, this + CC_FLAGS);
    let mut mode = rd32(c, this + CC_MODE);
    wr32(c, this + CC_FLAGS, flags & !1);
    if mode == 0x5d {
        mode = rd32(c, this + CC_DEFAULT);
    }
    gcall(c, SET_COLLISION_FLAG, NO_ARGS)?;
    crate::cameraalgorithms::call_chase_cam_controller_set_algorithm(
        c,
        this,
        mode,
        0,
        FpuF32::ONE.0,
    )?;
    Ok(())
}

/// `void ChaseCamController_ResetToDefault(this)` (0x162170): reset the state and select the
/// default algorithm (`+0x24`) at once.
pub fn chase_cam_reset_to_default(c: &mut Cpu, this: u32) -> R<()> {
    crate::camera_fields::call_reset_state(c, this)?;
    let default = rd32(c, this + CC_DEFAULT);
    crate::cameracontroller::call_chase_cam_controller_set_algorithm_immediate(
        c, this, default, 0,
    )?;
    Ok(())
}

/// `void ChaseCamController_EnterSpokeMode(this)` (0x1621a8): set the spoke-mode flag (bit 2)
/// and, unless a mode bit (0 or 1) was already set, blend to the spoke algorithm 0x42 with the
/// step `gp - 0x6b20` (`gp - 0x6b1c` when the rider's main state is 5) times `gp - 0x6b18`.
pub fn chase_cam_controller_enter_spoke_mode(c: &mut Cpu, this: u32) -> R<()> {
    let flags = rd32(c, this + CC_FLAGS) | 4;
    wr32(c, this + CC_FLAGS, flags);
    if flags & 3 == 0 {
        let object = rd32(c, this + CC_TARGET);
        let rider = target_rider(c, object);
        let state = gcall(c, RIDER_MAIN_STATE, [rider])?;
        let mut step = lit(c, 0x6b20);
        if state == 5 {
            step = lit(c, 0x6b1c);
        }
        let scale = lit(c, 0x6b18);
        crate::cameraalgorithms::call_chase_cam_controller_set_algorithm(
            c,
            this,
            0x42,
            0,
            (step * scale).0,
        )?;
    }
    Ok(())
}

/// `void ChaseCamController_ExitSpokeMode(this)` (0x162218): clear the spoke-mode flag (bit 2);
/// when neither mode bit (0, 1) was set, blend back to the default algorithm (`+0x24`) with the
/// step `gp - 0x6b14` (1/150 per 60 Hz tick: 2.5 s at any rate).
pub fn chase_cam_controller_exit_spoke_mode(c: &mut Cpu, this: u32) -> R<()> {
    let flags = rd32(c, this + CC_FLAGS);
    wr32(c, this + CC_FLAGS, flags & !4);
    if flags & 3 == 0 {
        let raw = lit(c, 0x6b14);
        c.f[12] = blend_rate_60(c, raw).0;
        let default = rd32(c, this + CC_DEFAULT);
        crate::cameraalgorithms::call_chase_cam_controller_set_algorithm(
            c, this, default, 0, c.f[12],
        )?;
    }
    Ok(())
}

/// `void ChaseCamController_StartPostRaceCamera(this)` (0x162258): unless the camera is in replay
/// mode (bit 0 of `+0x30`), blend to the post-race algorithm 0x44 with the step `gp - 0x6b10`
/// (1/60 per 60 Hz tick: a one-second blend at any rate).
pub fn chase_cam_start_post_race_camera(c: &mut Cpu, this: u32) -> R<()> {
    if rd32(c, this + CC_FLAGS) & 1 == 0 {
        let raw = lit(c, 0x6b10);
        let rate = blend_rate_60(c, raw).0;
        crate::cameraalgorithms::call_chase_cam_controller_set_algorithm(c, this, 0x44, 0, rate)?;
    }
    Ok(())
}

// Adapters.

fn a_matrix_chase_camera_algorithm_ctor(c: &mut Cpu) {
    adapt(c, e_matrix_chase_camera_algorithm_ctor)
}

fn e_matrix_chase_camera_algorithm_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(matrix_chase_camera_algorithm_ctor(c, a.w(0))?))
}

fn a_idle_chase_camera_algorithm_ctor(c: &mut Cpu) {
    adapt(c, e_idle_chase_camera_algorithm_ctor)
}

fn e_idle_chase_camera_algorithm_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(idle_chase_camera_algorithm_ctor(c, a.w(0))?))
}

fn a_matrix_chase_camera_algorithm_reset_for_rider(c: &mut Cpu) {
    adapt(c, e_matrix_chase_camera_algorithm_reset_for_rider)
}

fn e_matrix_chase_camera_algorithm_reset_for_rider(c: &mut Cpu, a: &Args) -> Done {
    matrix_chase_camera_algorithm_reset_for_rider(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_relative_chase_camera_algorithm_reset_for_rider(c: &mut Cpu) {
    adapt(c, e_relative_chase_camera_algorithm_reset_for_rider)
}

fn e_relative_chase_camera_algorithm_reset_for_rider(c: &mut Cpu, a: &Args) -> Done {
    relative_chase_camera_algorithm_reset_for_rider(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_spline_camera_algorithm_reset_for_rider(c: &mut Cpu) {
    adapt(c, e_spline_camera_algorithm_reset_for_rider)
}

fn e_spline_camera_algorithm_reset_for_rider(c: &mut Cpu, a: &Args) -> Done {
    spline_camera_algorithm_reset_for_rider(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_spline_camera_algorithm_dtor(c: &mut Cpu) {
    adapt(c, e_spline_camera_algorithm_dtor)
}

fn e_spline_camera_algorithm_dtor(c: &mut Cpu, a: &Args) -> Done {
    spline_camera_algorithm_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_relative_chase_camera_algorithm_update(c: &mut Cpu) {
    adapt(c, e_relative_chase_camera_algorithm_update)
}

fn e_relative_chase_camera_algorithm_update(c: &mut Cpu, a: &Args) -> Done {
    relative_chase_camera_algorithm_update(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_chase_cam_controller_dtor(c: &mut Cpu) {
    adapt(c, e_chase_cam_controller_dtor)
}

fn e_chase_cam_controller_dtor(c: &mut Cpu, a: &Args) -> Done {
    chase_cam_controller_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_chase_cam_controller_set_target(c: &mut Cpu) {
    adapt(c, e_chase_cam_controller_set_target)
}

fn e_chase_cam_controller_set_target(c: &mut Cpu, a: &Args) -> Done {
    chase_cam_controller_set_target(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_chase_cam_controller_set_default_algorithm(c: &mut Cpu) {
    adapt(c, e_chase_cam_controller_set_default_algorithm)
}

fn e_chase_cam_controller_set_default_algorithm(c: &mut Cpu, a: &Args) -> Done {
    chase_cam_controller_set_default_algorithm(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_chase_cam_controller_begin_script_camera(c: &mut Cpu) {
    adapt(c, e_chase_cam_controller_begin_script_camera)
}

fn e_chase_cam_controller_begin_script_camera(c: &mut Cpu, a: &Args) -> Done {
    chase_cam_controller_begin_script_camera(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_chase_cam_controller_clear_override(c: &mut Cpu) {
    adapt(c, e_chase_cam_controller_clear_override)
}

fn e_chase_cam_controller_clear_override(c: &mut Cpu, a: &Args) -> Done {
    chase_cam_controller_clear_override(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_chase_cam_reset_to_default(c: &mut Cpu) {
    adapt(c, e_chase_cam_reset_to_default)
}

fn e_chase_cam_reset_to_default(c: &mut Cpu, a: &Args) -> Done {
    chase_cam_reset_to_default(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_chase_cam_controller_enter_spoke_mode(c: &mut Cpu) {
    adapt(c, e_chase_cam_controller_enter_spoke_mode)
}

fn e_chase_cam_controller_enter_spoke_mode(c: &mut Cpu, a: &Args) -> Done {
    chase_cam_controller_enter_spoke_mode(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_chase_cam_controller_exit_spoke_mode(c: &mut Cpu) {
    adapt(c, e_chase_cam_controller_exit_spoke_mode)
}

fn e_chase_cam_controller_exit_spoke_mode(c: &mut Cpu, a: &Args) -> Done {
    chase_cam_controller_exit_spoke_mode(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_chase_cam_start_post_race_camera(c: &mut Cpu) {
    adapt(c, e_chase_cam_start_post_race_camera)
}

fn e_chase_cam_start_post_race_camera(c: &mut Cpu, a: &Args) -> Done {
    chase_cam_start_post_race_camera(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_relative_chase_camera_algorithm_ctor(c: &mut Cpu) {
    adapt(c, e_relative_chase_camera_algorithm_ctor)
}

fn e_relative_chase_camera_algorithm_ctor(c: &mut Cpu, a: &Args) -> Done {
    let tuning = a.f(0);
    Ok(Out::word(relative_chase_camera_algorithm_ctor(
        c,
        a.w(0),
        tuning,
    )?))
}

fn a_chase_cam_controller_init_state(c: &mut Cpu) {
    adapt(c, e_chase_cam_controller_init_state)
}

fn e_chase_cam_controller_init_state(c: &mut Cpu, a: &Args) -> Done {
    chase_cam_controller_init_state(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_chase_cam_controller_ctor(c: &mut Cpu) {
    adapt(c, e_chase_cam_controller_ctor)
}

fn e_chase_cam_controller_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(chase_cam_controller_ctor(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )?))
}

fn a_chase_cam_controller_push_algorithm(c: &mut Cpu) {
    adapt(c, e_chase_cam_controller_push_algorithm)
}

fn e_chase_cam_controller_push_algorithm(c: &mut Cpu, a: &Args) -> Done {
    let weight = a.f(0);
    chase_cam_controller_push_algorithm(c, a.w(0), a.w(1), weight)?;
    Ok(Out::VOID)
}

// --- List n6-camera-camera-3: more algorithm constructors, tuning getters, shake, pitch. -----

const MATH_ASIN: u32 = 0x0031_c128;
/// The look-at vector `CameraAlgorithm_GetLookAt` copies (`.lit4`).
const DEFAULT_LOOK_AT: u32 = 0x004f_f120;

/// `RiderCameraAlgorithm* RiderCameraAlgorithm_ctor(this)` (0x1622b0): the construction vtable,
/// the default field of view (`CameraAlgorithm_DefaultFov`, in `f0`) at `+0`, 10.0 at `+4`, the
/// `gp - 0x6b0c` constant at `+8`, the tag 0x53 and the final vtable. Returns `this`.
pub fn rider_camera_algorithm_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    wr32(c, this + 0x10, 0x0045_bde0);
    call_camera_algorithm_default_fov(c)?;
    let fov = c.f[0];
    let third = lit(c, 0x6b0c);
    algorithm_base(c, this, |b| {
        b.fov = fov;
        b.near = fc(10.0).0;
        b.far = third.0;
    });
    wr32(c, this + 0x10, 0x0045_bc38);
    algorithm_base(c, this, |b| b.algorithm_type = 0x53);
    Ok(this)
}

/// One draw of `Rand_NextMain` as a float in [0, 1): the mantissa under the exponent of 1.0,
/// minus 1.0.
fn rand_unit(c: &mut Cpu) -> R<FpuF32> {
    let v = gcall(c, RAND, NO_ARGS)?;
    Ok(FpuF32((v & 0x7f_ffff) | 0x3f80_0000) - FpuF32::ONE)
}

/// `void ChaseCameraAlgorithm_StartShake(this, float ampX, float ampY, float ampZ)` (0x1656b0):
/// arm a shake. Twelve random draws, each blended between a lower and an upper bound built from
/// the amplitudes, fill the shake state at `+0x254..+0x298` (two draws of the x/y pair each time
/// with `x + y * u`, the z pair as `-z + 2z * u`, and the halved set again, and the `gp - 0x68d4`
/// scaled one); the slide words (`+0x26c..+0x280`, `+0x29c..+0x2b0`, `+0x2b4`, `+0x2ec`) restart
/// at zero.
pub fn chase_camera_start_shake(c: &mut Cpu, this: u32, x: FpuF32, y: FpuF32, z: FpuF32) -> R<()> {
    let half = fc(0.5);
    let neg_z = -z;
    let two_z = z - neg_z;
    // The shake words `+0x254..+0x2b8` (`ChaseAlgorithm::shake`): the first set's limits and
    // offsets, the second set's (slots 12..18), the rest restarts at zero.
    let mut shake = [0u32; 25];
    let u = rand_unit(c)?;
    shake[shake_ix(0x254)] = (x + y * u).0;
    let u = rand_unit(c)?;
    shake[shake_ix(0x258)] = (x + y * u).0;
    let k = z * lit(c, 0x68d4);
    let neg_k = -k;
    let u = rand_unit(c)?;
    shake[shake_ix(0x25c)] = (x + y * u).0;
    let u = rand_unit(c)?;
    shake[shake_ix(0x260)] = (neg_z + two_z * u).0;
    let u = rand_unit(c)?;
    shake[shake_ix(0x264)] = (neg_z + two_z * u).0;
    let u = rand_unit(c)?;
    // The second set, at half the amplitudes.
    let two_k = k - neg_k;
    let x2 = x * half;
    let y2 = y * half;
    let k2 = k * half;
    let z2 = z * half;
    let neg_k2 = -k2;
    let neg_z2 = -z2;
    shake[shake_ix(0x268)] = (neg_k + two_k * u).0;
    let two_z2 = z2 - neg_z2;
    let u = rand_unit(c)?;
    shake[shake_ix(0x284)] = (x2 + y2 * u).0;
    let u = rand_unit(c)?;
    shake[shake_ix(0x288)] = (x2 + y2 * u).0;
    let u = rand_unit(c)?;
    shake[shake_ix(0x28c)] = (x2 + y2 * u).0;
    let u = rand_unit(c)?;
    shake[shake_ix(0x290)] = (neg_z2 + two_z2 * u).0;
    let u = rand_unit(c)?;
    shake[shake_ix(0x294)] = (neg_z2 + two_z2 * u).0;
    let u = rand_unit(c)?;
    let two_k2 = k2 - neg_k2;
    shake[shake_ix(0x298)] = (neg_k2 + two_k2 * u).0;
    with_chase(c, this, |a| {
        a.shake = shake;
        a.shaking_last_frame = 0;
    });
    Ok(())
}

/// The index of the shake word at byte offset `off` (`+0x254..+0x2b8`) in `ChaseAlgorithm::shake`.
fn shake_ix(off: u32) -> usize {
    ((off - 0x254) / 4) as usize
}

/// A shake word by byte offset.
fn shake_f(c: &mut Cpu, this: u32, off: u32) -> FpuF32 {
    chase_f(c, this, |a| a.shake[shake_ix(off)])
}

fn set_shake(c: &mut Cpu, this: u32, off: u32, v: u32) {
    with_chase(c, this, |a| a.shake[shake_ix(off)] = v);
}

/// `void ChaseCameraAlgorithm_SmoothPitch(this, float x, float y, float z, float w)` (0x1662a0):
/// the pitch (`+0x54`) takes a share `k` of the smoothed pitch (`+0x1d8`) and `1 - k` of its old
/// value, with `(k, target) = (w, y)` when the smoothed pitch is below the pitch and `(z, x)`
/// otherwise (`k` at another game rate: the same share per unit of time). The camera is re-aimed
/// (`RotateByPitch` of the eye-to-focus direction) and the angle between the two directions
/// (`pi/2 - asin` of their cosine, clamped to [-1, 1]; zero when the product of the lengths is
/// below `gp - 0x68c0`) limits `k` to `k / (angle / (target * gp - 0x68b8))` when it is larger.
/// The smoothed pitch and the pitch are blended again with it, the camera is re-aimed, the focus
/// moves to the eye plus the projection of the rig's offset on the aimed direction and
/// `CheckDistanceReset` corrects the distance.
///
/// The vectors the register-level callees fill (the two aimed directions, the rig's output) are
/// lent quadwords, each read back once.
pub fn chase_camera_algorithm_smooth_pitch(
    c: &mut Cpu,
    this: u32,
    x: FpuF32,
    y: FpuF32,
    z: FpuF32,
    w: FpuF32,
) -> R<()> {
    let one = FpuF32::ONE;
    let (smoothed, pitch) = read_chase(c, this, |a| (FpuF32(a.last_pitch), FpuF32(a.pitch)));
    let up = smoothed.lt(pitch);
    let (mut k, ang) = if up { (w, y) } else { (z, x) };
    if tick::rate(c) != 60 {
        k = keep_per_tick(c, k);
    }
    let old = chase_f(c, this, |a| a.pitch);
    let smoothed = chase_f(c, this, |a| a.last_pitch);
    with_chase(c, this, |a| a.pitch = (k * smoothed + (one - k) * old).0);
    // The first aimed direction.
    let d = vsub(
        chase_q(c, this, |a| a.target_pos),
        chase_q(c, this, |a| a.position),
    );
    let v = lend(c, 0x10, |c, buf| -> R<V4> {
        wrq(c, buf, d);
        call_chase_camera_algorithm_rotate_by_pitch(c, this, buf)?;
        Ok(rdq(c, buf))
    })?;
    let len_d = fp(vdot(d, d));
    let len_v = fp(vdot(v, v));
    let len = (len_d * len_v).sqrt();
    let floor = lit(c, 0x68c0);
    let angle = if !len.lt(floor) {
        let cos = fp(vdot(d, v)).div(len);
        let m1 = FpuF32(0xbf80_0000);
        let arg = if m1.le(cos) { cos.min(one) } else { m1 };
        c.f[12] = arg.0;
        gcall(c, MATH_ASIN, NO_ARGS)?;
        let asin = FpuF32(c.f[0]);
        lit(c, 0x68bc) - asin
    } else {
        FpuF32::ZERO
    };
    let limit = ang * lit(c, 0x68b8);
    let mut k2 = k;
    if limit.lt(angle) {
        let ratio = angle.div(limit);
        k2 = k.div(ratio);
    }
    let smoothed = chase_f(c, this, |a| a.last_pitch);
    let blended = k2 * smoothed + (one - k2) * old;
    with_chase(c, this, |a| {
        a.last_pitch = blended.0;
        a.pitch = blended.0;
    });
    // The second aimed direction, the rig's offset projected on it.
    let v2 = lend(c, 0x10, |c, buf| -> R<V4> {
        call_chase_camera_algorithm_rotate_by_pitch(c, this, buf)?;
        Ok(rdq(c, buf))
    })?;
    let rig = chase_target(c, this);
    let target = rig_quad(c, rig, 8)?;
    let eye = chase_q(c, this, |a| a.position);
    let off = vsub(target, eye);
    let t = fp(vdot(off, v2)).div(fp(vdot(v2, v2)));
    let focus = vadd(eye, vscale(v2, vu(t)));
    with_chase(c, this, |a| a.target_pos = q_lanes(focus));
    crate::chase_view::call_check_distance(c, this)?;
    Ok(())
}

/// `float ChaseCameraAlgorithm_DefaultHeadingP(void)` (0x167d88) / `_I` (0x167d98) / `_D`
/// (0x167da8): the constants at `gp - 0x6788`, `gp - 0x6784`, `gp - 0x6780`.
pub fn chase_camera_algorithm_default_heading_p(c: &mut Cpu) -> FpuF32 {
    lit(c, 0x6788)
}

pub fn chase_camera_algorithm_default_heading_i(c: &mut Cpu) -> FpuF32 {
    lit(c, 0x6784)
}

pub fn chase_camera_algorithm_default_heading_d(c: &mut Cpu) -> FpuF32 {
    lit(c, 0x6780)
}

/// `void ChaseCameraAlgorithm_ClearHeadingRing(this, float v)` (0x167db8): the cursor (`+0x3c`)
/// to 0, then five slots of the two sample rings (`+0x0` and `+0x14`) take `v` (`f12`: the
/// callers pass 0.0) and the five words at `+0x28` are cleared.
///
/// `this` points at the filter's state inside a chase algorithm (`+0x340`: `pid_input_history`,
/// `pid_result_history`, `pid_difference`, `pid_next_free_index`): the 0x40 bytes are lent to the
/// raw writes.
pub fn chase_camera_algorithm_clear_heading_ring(c: &mut Cpu, this: u32, v: FpuF32) {
    c.lend_span(this, 0x40, |c| {
        wr32(c, this + 0x3c, 0);
        for i in 0..5 {
            wrf(c, this + 4 * i, v);
            wrf(c, this + 0x14 + 4 * i, v);
            wr32(c, this + 0x28 + 4 * i, 0);
        }
    });
}

/// `float CameraAlgorithm_DefaultFov(void)` (0x167e30): the literal at `gp - 0x677c`.
pub fn camera_algorithm_default_fov(c: &mut Cpu) -> FpuF32 {
    lit(c, 0x677c)
}

/// `void* CameraAlgorithm_GetLookAt(out)` (0x167e40): copy the default look-at vector to `out`
/// and return `out`.
pub fn camera_algorithm_get_look_at(c: &mut Cpu, out: u32) -> u32 {
    let q = c.bus.read128(DEFAULT_LOOK_AT);
    c.bus.write128(out, q);
    out
}

/// `void CameraAlgorithm_Tick(this)` (0x167e68): the algorithm's virtual method 5.
pub fn camera_algorithm_tick(c: &mut Cpu, this: u32) -> R<()> {
    gvcall(c, this, 0x10, 5, &NO_ARGS)?;
    Ok(())
}

/// `void* RiderCameraAlgorithm_GetLookAt(out, this)` (0x167fa0): copy the look-at vector at
/// `this + 0x20` to `out` and return `out`.
pub fn rider_camera_algorithm_get_look_at(c: &mut Cpu, out: u32, this: u32) -> u32 {
    let look = chase_q(c, this, |a| a.target_pos);
    wrq(c, out, look);
    out
}

/// The four `ctor`s on top of `ChaseCameraAlgorithm_ctor`: the tag at `+0xc` and the vtable.
/// Lazy (0x1682b8): tag 0xd, `D_0045C628`.
pub fn lazy_chase_camera_algorithm_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    algorithm_ctor(c, this, CHASE_ALGORITHM_CTOR, 0xd, 0x0045_c628)
}

/// LookBack (0x168650): tag 0x20, `D_0045C6A0`.
pub fn look_back_chase_camera_algorithm_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    algorithm_ctor(c, this, CHASE_ALGORITHM_CTOR, 0x20, 0x0045_c6a0)
}

/// MidRight (0x1689c8): tag 9, `D_0045C538`.
pub fn mid_right_chase_camera_algorithm_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    algorithm_ctor(c, this, CHASE_ALGORITHM_CTOR, 0x9, 0x0045_c538)
}

/// MidLeft (0x168cd8): tag 9, `D_0045C5B0`.
pub fn mid_left_chase_camera_algorithm_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    algorithm_ctor(c, this, CHASE_ALGORITHM_CTOR, 0x9, 0x0045_c5b0)
}

/// The `*_ResetForRider` of the look-back and mid-right cameras: as the matrix one, but the
/// initialisation takes `f12` from `gp - f12_off` and `f13 = 300.0`.
fn chase_reset_for_rider_300(c: &mut Cpu, this: u32, id: u32, f12_off: u32) -> R<()> {
    if !rider_matches(c, this, id)? {
        return Ok(());
    }
    call_chase_camera_algorithm_reset_for_rider(c, this, id)?;
    c.f[12] = lit(c, f12_off).0;
    crate::chase_view::call_init_from_rider(c, this, c.f[12], 0x4396_0000)?;
    gvcall(c, this, 0x10, 5, &NO_ARGS)?;
    Ok(())
}

/// `LookBackChaseCameraAlgorithm_ResetForRider(this, id)` (0x168940): `f12` from `gp - 0x66d4`.
pub fn look_back_chase_camera_algorithm_reset_for_rider(c: &mut Cpu, this: u32, id: u32) -> R<()> {
    chase_reset_for_rider_300(c, this, id, 0x66d4)
}

/// `MidRightChaseCameraAlgorithm_ResetForRider(this, id)` (0x168c50): `f12` from `gp - 0x6610`.
pub fn mid_right_chase_camera_algorithm_reset_for_rider(c: &mut Cpu, this: u32, id: u32) -> R<()> {
    chase_reset_for_rider_300(c, this, id, 0x6610)
}

/// `float MidRightChaseCameraAlgorithm_GetEyeDrop(this)` (0x168a30): the constant at
/// `gp - 0x66d0`.
pub fn mid_right_chase_camera_algorithm_get_eye_drop(c: &mut Cpu) -> FpuF32 {
    lit(c, 0x66d0)
}

/// `void MidRightChaseCameraAlgorithm_GetTuning(this, out)` (0x168a40): the four constants at
/// `gp - 0x66cc`, `- 0x66c8`, `- 0x66c4`, `- 0x66c0` go to `out + 4`, `+ 0`, `+ 0xc`, `+ 8`, and
/// `out + 0x10 = 1`.
pub fn mid_right_chase_camera_algorithm_get_tuning(c: &mut Cpu, out: u32) {
    let t = mid_right_chase_camera_algorithm_get_tuning_value(c);
    store_tuning(c, out, t);
}

/// The owned core of the getter above (`ChaseCameraAlgorithm_PostUpdate` calls it directly):
/// `(x, y, z, w)`, flag set.
pub fn mid_right_chase_camera_algorithm_get_tuning_value(c: &mut Cpu) -> ChaseTuning {
    let y = lit(c, 0x66cc);
    let x = lit(c, 0x66c8);
    let w = lit(c, 0x66c4);
    let z = lit(c, 0x66c0);
    Some([x, y, z, w])
}

/// `float MidLeftChaseCameraAlgorithm_GetEyeDrop(this)` (0x168d40): the constant at
/// `gp - 0x660c`.
pub fn mid_left_chase_camera_algorithm_get_eye_drop(c: &mut Cpu) -> FpuF32 {
    lit(c, 0x660c)
}

// Adapters of list 3.

fn a_rider_camera_algorithm_ctor(c: &mut Cpu) {
    adapt(c, e_rider_camera_algorithm_ctor)
}

fn e_rider_camera_algorithm_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_camera_algorithm_ctor(c, a.w(0))?))
}

fn a_lazy_chase_camera_algorithm_ctor(c: &mut Cpu) {
    adapt(c, e_lazy_chase_camera_algorithm_ctor)
}

fn e_lazy_chase_camera_algorithm_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(lazy_chase_camera_algorithm_ctor(c, a.w(0))?))
}

fn a_look_back_chase_camera_algorithm_ctor(c: &mut Cpu) {
    adapt(c, e_look_back_chase_camera_algorithm_ctor)
}

fn e_look_back_chase_camera_algorithm_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(look_back_chase_camera_algorithm_ctor(c, a.w(0))?))
}

fn a_mid_right_chase_camera_algorithm_ctor(c: &mut Cpu) {
    adapt(c, e_mid_right_chase_camera_algorithm_ctor)
}

fn e_mid_right_chase_camera_algorithm_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(mid_right_chase_camera_algorithm_ctor(c, a.w(0))?))
}

fn a_mid_left_chase_camera_algorithm_ctor(c: &mut Cpu) {
    adapt(c, e_mid_left_chase_camera_algorithm_ctor)
}

fn e_mid_left_chase_camera_algorithm_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(mid_left_chase_camera_algorithm_ctor(c, a.w(0))?))
}

fn a_camera_algorithm_tick(c: &mut Cpu) {
    adapt(c, e_camera_algorithm_tick)
}

fn e_camera_algorithm_tick(c: &mut Cpu, a: &Args) -> Done {
    camera_algorithm_tick(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_look_back_chase_camera_algorithm_reset_for_rider(c: &mut Cpu) {
    adapt(c, e_look_back_chase_camera_algorithm_reset_for_rider)
}

fn e_look_back_chase_camera_algorithm_reset_for_rider(c: &mut Cpu, a: &Args) -> Done {
    look_back_chase_camera_algorithm_reset_for_rider(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_mid_right_chase_camera_algorithm_reset_for_rider(c: &mut Cpu) {
    adapt(c, e_mid_right_chase_camera_algorithm_reset_for_rider)
}

fn e_mid_right_chase_camera_algorithm_reset_for_rider(c: &mut Cpu, a: &Args) -> Done {
    mid_right_chase_camera_algorithm_reset_for_rider(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_chase_camera_start_shake(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (x, y, z) = (farg(c, 0), farg(c, 1), farg(c, 2));
    let r = chase_camera_start_shake(c, arg(c, 0), x, y, z);
    done_void(c, ra, r);
}

fn a_chase_camera_algorithm_smooth_pitch(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (x, y, z, w) = (farg(c, 0), farg(c, 1), farg(c, 2), farg(c, 3));
    let r = chase_camera_algorithm_smooth_pitch(c, arg(c, 0), x, y, z, w);
    done_void(c, ra, r);
}

fn a_chase_camera_algorithm_default_heading_p(c: &mut Cpu) {
    adapt(c, e_chase_camera_algorithm_default_heading_p)
}

fn e_chase_camera_algorithm_default_heading_p(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::fpu(chase_camera_algorithm_default_heading_p(c)))
}

fn a_chase_camera_algorithm_default_heading_i(c: &mut Cpu) {
    adapt(c, e_chase_camera_algorithm_default_heading_i)
}

fn e_chase_camera_algorithm_default_heading_i(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::fpu(chase_camera_algorithm_default_heading_i(c)))
}

fn a_chase_camera_algorithm_default_heading_d(c: &mut Cpu) {
    adapt(c, e_chase_camera_algorithm_default_heading_d)
}

fn e_chase_camera_algorithm_default_heading_d(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::fpu(chase_camera_algorithm_default_heading_d(c)))
}

fn a_camera_algorithm_default_fov(c: &mut Cpu) {
    adapt(c, e_camera_algorithm_default_fov)
}

fn e_camera_algorithm_default_fov(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::fpu(camera_algorithm_default_fov(c)))
}

fn a_mid_right_chase_camera_algorithm_get_eye_drop(c: &mut Cpu) {
    adapt(c, e_mid_right_chase_camera_algorithm_get_eye_drop)
}

fn e_mid_right_chase_camera_algorithm_get_eye_drop(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::fpu(mid_right_chase_camera_algorithm_get_eye_drop(c)))
}

fn a_mid_left_chase_camera_algorithm_get_eye_drop(c: &mut Cpu) {
    adapt(c, e_mid_left_chase_camera_algorithm_get_eye_drop)
}

fn e_mid_left_chase_camera_algorithm_get_eye_drop(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::fpu(mid_left_chase_camera_algorithm_get_eye_drop(c)))
}

fn a_chase_camera_algorithm_clear_heading_ring(c: &mut Cpu) {
    adapt(c, e_chase_camera_algorithm_clear_heading_ring)
}

fn e_chase_camera_algorithm_clear_heading_ring(c: &mut Cpu, a: &Args) -> Done {
    let v = a.f(0);
    chase_camera_algorithm_clear_heading_ring(c, a.w(0), v);
    Ok(Out::VOID)
}

fn a_camera_algorithm_get_look_at(c: &mut Cpu) {
    adapt(c, e_camera_algorithm_get_look_at)
}

fn e_camera_algorithm_get_look_at(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(camera_algorithm_get_look_at(c, a.w(0))))
}

fn a_rider_camera_algorithm_get_look_at(c: &mut Cpu) {
    adapt(c, e_rider_camera_algorithm_get_look_at)
}

fn e_rider_camera_algorithm_get_look_at(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_camera_algorithm_get_look_at(
        c,
        a.w(0),
        a.w(1),
    )))
}

fn a_mid_right_chase_camera_algorithm_get_tuning(c: &mut Cpu) {
    adapt(c, e_mid_right_chase_camera_algorithm_get_tuning)
}

fn e_mid_right_chase_camera_algorithm_get_tuning(c: &mut Cpu, a: &Args) -> Done {
    mid_right_chase_camera_algorithm_get_tuning(c, a.w(1));
    Ok(Out::VOID)
}

// The replacements of this unit: (address, adapter, name).
// --- List n6-camera-camera-4: the camera's construction and view update, the chase algorithm's
// angles, output view, shake and heading, the streamer's view, the jitterer. -------------------

const DEFAULT3_CTOR: u32 = 0x0017_6d68;
/// `cWorldCache_StreamerGetViewClearance(cache, view, out, out_clearance)`.
const STREAMER_VIEW_CLEARANCE: u32 = 0x003a_96e0;
/// `ChaseCameraAlgorithm_ComputeAngles(this, flag)`, `_BuildOutputView(this)` and
/// `_GetView(out, this)` (the position at `+0x60` and the orientation at `+0x70` copied out).
const COMPUTE_ANGLES: u32 = 0x0016_6640;
const BUILD_OUTPUT_VIEW: u32 = 0x0016_6f90;
const GET_VIEW: u32 = 0x0016_73a0;
const WORLD_PAINTER_UPDATE_VIEW: u32 = 0x002e_d490;
const WORLD_PAINTER_GET_CAMERA: u32 = 0x002e_e3b8;
/// The identity-like base matrix (`0x4ff1a0`), the pitch axis (`0x4ff150`) and the view matrix
/// the camera's orientation is multiplied into (`0x4c53a0`).
const ROT_BASE: u32 = 0x004f_f1a0;
const ROT_PITCH_AXIS: u32 = 0x004f_f150;
const VIEW_BASE_MATRIX: u32 = 0x004c_53a0;
const CA_SPLINE_C: u32 = 0x334;
// The camera's view parameters and the rider index, the fields of the script camera.

/// `float InputBinding_EvalFloat(InputBinding* this, int a1)` (0x320bf0): the binding's map
/// (`+4`) evaluated with its code (`+0`) and `a1` (`InputMap_EvalFloat(map, code, a1)`; the
/// value in `f12` goes on to the callee). Returns the callee's `f0`.
pub fn input_binding_eval_float(c: &mut Cpu, this: u32, a1: u32) -> R<FpuF32> {
    let (code, map) = read_input(c, this, |i| (i.pad, i.map));
    ssx3_game_input::inputmap::call_eval_float(c, map, code, a1)?;
    Ok(FpuF32(c.f[0]))
}

/// `MidLeftChaseCameraAlgorithm_GetTuning(this, out)` (0x168d50): the four constants at
/// `gp - 0x6608`, `- 0x6604`, `- 0x6600`, `- 0x65fc` go to `out + 4`, `+ 0`, `+ 0xc`, `+ 8`, and
/// `out + 0x10 = 1`.
pub fn mid_left_chase_camera_algorithm_get_tuning(c: &mut Cpu, out: u32) {
    let t = mid_left_chase_camera_algorithm_get_tuning_value(c);
    store_tuning(c, out, t);
}

/// The owned core of the getter above (`ChaseCameraAlgorithm_PostUpdate` calls it directly):
/// `(x, y, z, w)`, flag set.
pub fn mid_left_chase_camera_algorithm_get_tuning_value(c: &mut Cpu) -> ChaseTuning {
    let y = lit(c, 0x6608);
    let x = lit(c, 0x6604);
    let w = lit(c, 0x6600);
    let z = lit(c, 0x65fc);
    Some([x, y, z, w])
}

/// `MidLeftChaseCameraAlgorithm_ResetForRider(this, id)` (0x168f60): as the look-back and
/// mid-right ones, `f12` from `gp - 0x654c`.
pub fn mid_left_chase_camera_reset_for_rider(c: &mut Cpu, this: u32, id: u32) -> R<()> {
    chase_reset_for_rider_300(c, this, id, 0x654c)
}

/// `ChaseCameraAlgorithm_CheckDistanceReset_Wrapper(this)` (0x166530): `CheckDistanceReset`,
/// whose result it returns.
pub fn chase_camera_check_distance_reset_wrapper(c: &mut Cpu, this: u32) -> R<u32> {
    crate::chase_view::call_check_distance(c, this)
}

/// `ChaseCameraAlgorithm::~ChaseCameraAlgorithm(this, flags)` (0x162458): the construction
/// vtable, the five splines' destructors (`+0x334`, `+0x328`, `+0x31c`, `+0x310`, `+0x304`,
/// flag 2), the base vtable and `operator delete(this)` when `flags & 1`.
pub fn chase_camera_algorithm_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    // The typed chase algorithm ends here: some live in a caller's stack frame (the front end's
    // character screens), which other code reuses as soon as it returns.
    c.release_object(this);
    wr32(c, this + 0x10, 0x0045_bbc0);
    for off in [
        CA_SPLINE_C,
        CA_SPLINE_B,
        CA_SPLINE_A,
        CA_LAND_SPLINE_B,
        CA_LAND_SPLINE_A,
    ] {
        ssx3_game_bx::cubicspline_7::call_ccsi_cubic_spline_dtor(c, this + off, 2)?;
    }
    wr32(c, this + 0x10, 0x0045_bde0);
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

/// `ManualChaseCameraAlgorithm::~ManualChaseCameraAlgorithm(this, flags)` (0x160478): the
/// vtable `D_0045BAD0`, then the base destructor with the same flags.
pub fn manual_chase_camera_algorithm_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    wr32(c, this + 0x10, 0x0045_bad0);
    call_chase_camera_algorithm_dtor(c, this, flags)?;
    Ok(())
}

/// `CameraWobble* CameraWobble_Init(w)` (0x15fff0): the six words at `+0..+0x14` cleared,
/// `+0x28` and `+0x2c` set to the constant at `gp - 0x6c2c`, `+0x20` and `+0x24` to the one at
/// `gp - 0x6c28`. Returns `w`.
pub fn camera_wobble_init(c: &mut Cpu, this: u32) -> u32 {
    let a = lit(c, 0x6c2c);
    let b = lit(c, 0x6c28);
    wrf(c, this + 0x2c, a);
    wrf(c, this + 0x24, b);
    wrf(c, this + 0x28, a);
    for off in [0x0, 0x4, 0x8, 0xc, 0x10, 0x14] {
        wr32(c, this + off, 0);
    }
    wrf(c, this + 0x20, b);
    this
}

/// `void CameraWobble_UpdateTarget(this, float amount)` (0x160028): the positional jitterer
/// (`from` at `+0`/`+4`, `to` at `+0xc`/`+0x10`, the amount at `+0x18`, the timer at `+0x20`,
/// the period at `+0x28`). A zero `amount` clears the timer and both points. Otherwise, once
/// the timer has passed the period, `to` becomes `from` and takes two new random offsets in
/// [-1, 1) (`2 * (u - 0.5)`) with the timer back at zero; until then the timer grows by the
/// constant at `gp - 0x6c24`.
pub fn camera_wobble_update_target(c: &mut Cpu, this: u32, amount: FpuF32) -> R<()> {
    wrf(c, this + 0x18, amount);
    if amount.eq_s(FpuF32::ZERO) {
        for off in [0x20, 0x0, 0x4, 0xc, 0x10] {
            wr32(c, this + off, 0);
        }
        return Ok(());
    }
    let timer = rdf(c, this + 0x20);
    let period = rdf(c, this + 0x28);
    if !period.lt(timer) {
        let step = lit(c, 0x6c24);
        wrf(c, this + 0x20, timer + step);
        return Ok(());
    }
    let to_x = rd32(c, this + 0xc);
    let to_y = rd32(c, this + 0x10);
    wr32(c, this, to_x);
    wr32(c, this + 4, to_y);
    let half = fc(0.5);
    let u = rand_unit(c)?;
    let v = u - half;
    wrf(c, this + 0xc, v + v);
    let u = rand_unit(c)?;
    wr32(c, this + 0x20, 0);
    let v = u - half;
    wrf(c, this + 0x10, v + v);
    Ok(())
}

/// `void GameCamera_UpdateStreamView(this)` (0x15ec98): keep the world streamer's view of this
/// camera. `r` is the camera's `+8` (clamped to [0, `gp - 0x6c68`] unless the camera object's
/// mode word (`+0x10`) is 1) and `near = clamp(r * (gp - 0x6c64), gp - 0x6c60, gp - 0x6c5c)`.
/// The streamer's view `+0xb0` is set to centre `+0x20`, radius `1.5 * r` (`f12`), the "blocked"
/// word `+0xb4` is cleared and becomes 1 when the streamer reports a clearance that reaches
/// `near` or `r`.
///
/// The streamer's two outputs live in a 0x70-byte frame at the old offsets (`+0x0`, `+0x10`).
pub fn game_camera_update_stream_view(c: &mut Cpu, this: u32) -> R<()> {
    let game = game_module(c);
    let cameras = c.read_object::<GameModule, _>(game, |g| g.view_man);
    let mode = view_count(c, cameras);
    let raw = cam_f(c, this, |g| g.far);
    let r = if mode != 1 {
        let top = lit(c, 0x6c68);
        if FpuF32::ZERO.le(raw) {
            raw.min(top)
        } else {
            FpuF32::ZERO
        }
    } else {
        raw
    };
    let scaled = r * lit(c, 0x6c64);
    let floor = lit(c, 0x6c60);
    let ceiling = lit(c, 0x6c5c);
    let near = if floor.le(scaled) {
        scaled.min(ceiling)
    } else {
        floor
    };
    c.f[12] = (r * fc(1.5)).0;
    let view = cam_word(c, this, |g| g.stream_focus_id as u32);
    let cache = current_cache(c);
    set_view_in_use(c, cache, view, true);
    let view = cam_word(c, this, |g| g.stream_focus_id as u32);
    let eye = c.read_object::<GameCamera, _>(this, |g| g.eye.map(VuF32));
    move_view(c, streamer(cache), view, eye, r * fc(1.5));
    c.object::<GameCamera>(this).stream_ready = 0;
    // The streamer fills a point and the clearance through pointers: lent guest memory.
    let view = cam_word(c, this, |g| g.stream_focus_id as u32);
    let (found, clearance) = lend(c, 0x20, |c, buf| -> R<(u32, FpuF32)> {
        let found = gcall(
            c,
            STREAMER_VIEW_CLEARANCE,
            [streamer(cache), view, buf, buf + 0x10],
        )?;
        Ok((found, rdf(c, buf + 0x10)))
    })?;
    if found != 0 && (near.le(clearance) || r.le(clearance)) {
        c.object::<GameCamera>(this).stream_ready = 1;
    }
    Ok(())
}

/// `float RiderCameraTarget_v23(this)` (0x15f780): the angle between the rider state's two
/// direction vectors (`+0x20` and `-(+0x10)`): `gp - 0x6c4c - asin(cos)`, `cos` the dot product
/// over the square root of the product of the squared lengths, clamped to [-1, 1]; 0 when
/// either vector is zero or that root is below `gp - 0x6c50`.
pub fn rider_camera_target_v23(c: &mut Cpu, this: u32) -> R<FpuF32> {
    let rider = target_rider(c, this);
    let state = read_rider(c, rider, |r| r.air_predictor);
    let (a, b) = read_air_predictor(c, state, |x| {
        (
            vec_lanes(x.guess_land_normal),
            vec_lanes(x.guess_land_velocity),
        )
    });
    let zero = FpuF32::ZERO;
    if !(zero.lt(fp(vdot(a, a))) && zero.lt(fp(vdot(b, b)))) {
        return Ok(zero);
    }
    let neg_b = vscale(b, VuF32(0xbf80_0000));
    let len_c = fp(vdot(neg_b, neg_b));
    let len_a = fp(vdot(a, a));
    let len = (len_a * len_c).sqrt();
    let eps = lit(c, 0x6c50);
    if len.lt(eps) {
        return Ok(zero);
    }
    let cos = fp(vdot(a, neg_b)).div(len);
    let m1 = FpuF32(0xbf80_0000);
    let arg = if m1.le(cos) { cos.min(FpuF32::ONE) } else { m1 };
    c.f[12] = arg.0;
    gcall(c, MATH_ASIN, NO_ARGS)?;
    let asin = FpuF32(c.f[0]);
    Ok(lit(c, 0x6c4c) - asin)
}

/// `GameCamera* GameCamera_ctor(this, a1)` (0x15dc70): the camera base, the embedded default
/// chase algorithm (`+0xc0`), and the manual (`+0xa4`, 0x20 bytes), chase (`+0xa8`, 0x44) and
/// script (`+0xac`, 0x20) controllers, each allocated with `EA_MemAllocNamed` and constructed
/// with the camera; the viewport word `+0xb0` is -1, the flag `+0xb4`, the collision fields
/// (`+0x450..+0x460`, `+0x4a0`) are cleared, the contact normal (`+0x470`) is world up, the
/// safe eye (`+0x490`) the manual axis and `+0x4a4` is 1. Returns `this`.
pub fn game_camera_ctor(c: &mut Cpu, this: u32, a1: u32) -> R<u32> {
    crate::camera_base::call_construct(c, this)?;
    wr32(c, this + CAM_VTABLE, CAM_VTABLE_DESTROYING);
    // The register-level constructors below get the camera's address.
    c.release_object(this);
    crate::cameratriggerfactory_4::call_default_3_chase_camera_algorithm_ctor(
        c,
        this + CAM_DEFAULT3,
    )?;
    let object = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, 0x20, 0x0045_b748, 0, 0)?;
    let manual = crate::cameracontroller::call_manual_cam_controller_ctor(c, object, this)?;
    c.object::<GameCamera>(this).manual_controller = manual;
    c.release_object(this);
    let object = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, 0x44, 0x0045_b760, 0, 0)?;
    let chase = call_chase_cam_controller_ctor(c, object, a1, this)?;
    c.object::<GameCamera>(this).chase_controller = chase;
    c.release_object(this);
    let object = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, 0x20, 0x0045_b778, 0, 0)?;
    let script = crate::scriptcontroller::call_script_cam_controller_ctor(c, object, a1, this)?;
    let up = lanes(c.bus.read128(WORLD_UP));
    let axis = lanes(c.bus.read128(MANUAL_AXIS));
    let g = c.object::<GameCamera>(this);
    g.script_controller = script;
    g.stream_focus_id = -1;
    g.stream_ready = 0;
    g.shake_variance = 0;
    g.shaking = 0;
    g.shaking_last_frame = 0;
    g.shake_type = 0;
    g.last_ground_move = 0;
    g.last_ground_normal = up;
    g.safe_position_invalid = 1;
    g.last_safe_position = axis;
    g.using_safe_position = 0;
    Ok(this)
}

/// `void GameCamera_Init(this, int index, float a, float b, float c)` (0x15de60): store the
/// view parameters (`f12` at `+0xc`, `f13` at `+0x10`, `f14` at `+0x14`) and the rider index
/// (`+0x18`), clear the lift, point the manual controller (`+0xa4`) at the application's
/// viewport 0 (`app + 0xb0`) and select algorithm 0x51, point the chase controller (`+0xa8`)
/// at the viewport `index` (`app + 0xb0 + 4 * index`), give it a new 8-byte camera target
/// (vtable `D_0045B7A8`, rider `index` of the game's rider table: `game->+0xc`, `+0x28 + 4 *
/// index`), hand the target to the chase controller and to the rider camera algorithm
/// (`+0xc0`), install algorithm 0x4c with weight 1.0, reset the default chase, clear
/// `+0x454..+0x45c`, and set the script viewport (`+0xb0`: 0 for index 0, 1 for index 1,
/// untouched otherwise) and `+0xb4 = 0`; the script controller (`+0xac`) points at viewport 0.
pub fn game_camera_init(
    c: &mut Cpu,
    this: u32,
    index: u32,
    f12: FpuF32,
    f13: FpuF32,
    f14: FpuF32,
) -> R<()> {
    let app = rd32(c, SSX_APP);
    let slot = index << 2;
    {
        let g = c.object::<GameCamera>(this);
        g.min_near = f13.0;
        g.max_far = f14.0;
        g.max_fov = f12.0;
        g.view_index = index as i32;
        g.last_ground_move = 0;
    }
    let [manual, _, _] = cam_controllers(c, this);
    let viewport = rd32(c, app + 0xb0);
    wr32(c, manual + 0xc, viewport);
    let [manual, _, _] = cam_controllers(c, this);
    call_manual_cam_controller_select_algorithm(c, manual, 0x51)?;
    let app = rd32(c, SSX_APP);
    let [_, chase, _] = cam_controllers(c, this);
    let viewport = rd32(c, app.wrapping_add(slot) + 0xb0);
    wr32(c, chase + 0xc, viewport);
    let target = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, 8, 0x0045_b790, 0, 0)?;
    wr32(c, target, 0x0045_b7a8);
    // The target is typed from here on (its rider; the vptr stays raw for the virtual calls).
    adopt_rider_camera_target(c, target);
    let game = game_module(c);
    let [_, chase, _] = cam_controllers(c, this);
    let ai = c.read_object::<GameModule, _>(game, |g| g.ai);
    // The rider table starts at `+0x28` of the AI; the old body took whatever `index << 2`
    // addressed from there (index -1 reads the second podium actor).
    let rider_at = 0x28u32.wrapping_add(slot);
    let rider = match rider_at {
        0x20..=0x3f => c.read_object::<Ai, _>(ai, |a| {
            let at = ((rider_at - 0x20) / 4) as usize;
            if at < 2 {
                a.podium_actors[at]
            } else {
                a.riders[at - 2]
            }
        }),
        _ => {
            (c.hooks.fatal)(
                c,
                0x0015_de60,
                &format!("GameCamera_Init: rider index {index:#x} is past the AI's rider table"),
            );
            return Err(Unwound);
        }
    };
    with_rider_camera_target(c, target, |t| t.rider = rider);
    call_chase_cam_controller_set_target(c, chase, target)?;
    c.f[12] = FpuF32::ONE.0;
    let [_, chase, _] = cam_controllers(c, this);
    crate::chase_controller::call_set_override_algorithm(c, chase, 0x4c, 0)?;
    crate::camera_fields::call_set_target(c, this + CAM_DEFAULT3, target)?;
    // The default-chase reset reads and writes the camera in guest RAM.
    c.release_object(this);
    crate::chase_view::call_reset_default_chase(c, this)?;
    {
        let g = c.object::<GameCamera>(this);
        g.shake_variance = 0;
        g.shaking = 0;
        g.shaking_last_frame = 0;
        match index {
            0 => g.stream_focus_id = 0,
            1 => g.stream_focus_id = 1,
            _ => {}
        }
        g.stream_ready = 0;
    }
    let app = rd32(c, SSX_APP);
    let [_, _, script] = cam_controllers(c, this);
    let viewport = rd32(c, app + 0xb0);
    wr32(c, script + 0xc, viewport);
    Ok(())
}

// --- The view's matrices. ----------------------------------------------------------------------

/// Four quadwords (a 4x4 matrix, row by row).
fn rdq4(c: &mut Cpu, a: u32) -> [V4; 4] {
    [
        rdq(c, a),
        rdq(c, a + 0x10),
        rdq(c, a + 0x20),
        rdq(c, a + 0x30),
    ]
}

fn rd_axis(c: &mut Cpu, a: u32) -> [FpuF32; 3] {
    [rdf(c, a), rdf(c, a + 4), rdf(c, a + 8)]
}

/// One row of `t * rows` as the VU0 macro code builds it: `mula` (`rows[0] * t.x`), `madda`
/// (`+ rows[1] * t.y`, `+ rows[2] * t.z`) and `madd` (`+ rows[3] * t.w`), lane by lane.
fn vmat_row(rows: &[V4; 4], t: V4) -> V4 {
    let mut out = [VuF32::ZERO; 4];
    for (l, lane) in out.iter_mut().enumerate() {
        let acc = rows[0][l] * t[0];
        let acc = VuF32::madd(acc, rows[1][l], t[1]);
        let acc = VuF32::madd(acc, rows[2][l], t[2]);
        *lane = VuF32::madd(acc, rows[3][l], t[3]);
    }
    out
}

/// The rotation about `axis` by the angle with this sine and cosine, as the old bodies build it
/// (`t = 1 - cos`; the FPU operations in their order): three rows of three with the w lanes
/// zero. `f12` / `f13` are what the register-level code leaves in those registers afterwards
/// (`sin * ax`, `sin * az`).
struct Rotation {
    rows: [V4; 3],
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
        ],
        f12: s_ax,
        f13: s_az,
    }
}

/// `Math_SinCos(angle, sin_at, cos_at)`: the angle in `f12`, the sine and cosine written through
/// the pointers (two lent words); returns them.
fn sincos_call(c: &mut Cpu, angle: FpuF32) -> R<(FpuF32, FpuF32)> {
    c.f[12] = angle.0;
    lend(c, 0x10, |c, at| -> R<(FpuF32, FpuF32)> {
        ssx3_game_util::math_sincos::call_sin_cos(c, at, at + 4, c.f[12])?;
        Ok((rdf(c, at), rdf(c, at + 4)))
    })
}

/// A virtual method of an algorithm object (vtable at `+0x10`: `{ short delta; short; fn }` at
/// byte offset `slot_off`) of the shape `fn(out, algorithm + delta)`. `out` is lent guest memory
/// for the `N` quadwords the method fills; returns them.
fn alg_out<const N: usize>(c: &mut Cpu, alg: u32, slot_off: u32) -> R<[V4; N]> {
    let vt = rd32(c, alg + 0x10);
    let delta = c.lh(vt.wrapping_add(slot_off)) as u32;
    let f = rd32(c, vt.wrapping_add(slot_off + 4));
    lend(c, 0x10 * N as u32, |c, out| -> R<[V4; N]> {
        gcall(c, f, [out, alg.wrapping_add(delta)])?;
        Ok(std::array::from_fn(|i| rdq(c, out + 0x10 * i as u32)))
    })
}

/// `CameraAlgorithm_GetView(out, algorithm)`: the position and orientation it writes to `out`
/// (lent guest memory).
fn get_view_call(c: &mut Cpu, algorithm: u32) -> R<[V4; 2]> {
    lend(c, 0x20, |c, out| -> R<[V4; 2]> {
        crate::camera_fields::call_get_view(c, out, algorithm)?;
        Ok([rdq(c, out), rdq(c, out + 0x10)])
    })
}

/// `void ChaseCameraAlgorithm_RotateByPitch(this, Vec4* out)` (0x1668b8): `out` gets the first
/// row of `base * R(pitch) * R(heading)` (`base` the matrix at `0x4ff1a0`; the pitch `-this[0x54]`
/// about the axis at `0x4ff150`, the heading `-this[0x50]` about world up; every product the
/// VU0 `mula` chain, the rotation rows the FPU's). The fourth row of the first product's
/// right operand is the quad at `0x4ff130`.
///
/// `Math_SinCos` writes the two sine / cosine pairs through pointers (lent words, read back at
/// once). `f13` is `sin * az` of the first rotation at the second call, as the old body left it.
pub fn chase_camera_algorithm_rotate_by_pitch(c: &mut Cpu, this: u32, out: u32) -> R<()> {
    let base = rdq4(c, ROT_BASE);
    let axis_q = rdq(c, MANUAL_AXIS);
    let pitch = -chase_f(c, this, |a| a.pitch);
    let (sin, cos) = sincos_call(c, pitch)?;
    let axis = rd_axis(c, ROT_PITCH_AXIS);
    let r1 = axis_angle_rows(axis, sin, cos);
    let s = [r1.rows[0], r1.rows[1], r1.rows[2], base[3]];
    let t = [base[0], base[1], base[2], axis_q];
    let p = [
        vmat_row(&s, t[0]),
        vmat_row(&s, t[1]),
        vmat_row(&s, t[2]),
        vmat_row(&s, t[3]),
    ];
    let heading = -chase_f(c, this, |a| a.heading);
    c.f[13] = r1.f13.0;
    let (sin, cos) = sincos_call(c, heading)?;
    let axis = rd_axis(c, WORLD_UP);
    let r2 = axis_angle_rows(axis, sin, cos);
    let s = [r2.rows[0], r2.rows[1], r2.rows[2], p[3]];
    let row = vmat_row(&s, p[0]);
    wrq(c, out, row);
    Ok(())
}

/// `void ChaseCameraAlgorithm_BuildOutputView(this)` (0x166f90): the view matrix of the
/// algorithm: `this[0x4c] = 1`, the translation row `(this[0x40..0x4c]) * base` (`base` at
/// `0x4ff1a0`), then as `RotateByPitch` the pitch rotation (`-this[0x54]`, axis at `0x4ff150`)
/// and the heading rotation (`-this[0x50]`, world up) multiplied in (all four rows this time).
/// `Mat4_ToPosQuat` turns the matrix into a position and a quaternion: the position goes to
/// `this[0x60]`, the quaternion with its x, y and z negated to `this[0x70]`.
///
/// The matrix `Mat4_ToPosQuat` reads and its output are lent guest memory (the matrix at
/// `+0x0`, the output at `+0x40`), as are the sine / cosine words of `Math_SinCos`; `f12` /
/// `f13` at the conversion are `sin * ax` and `sin * az` of the heading rotation, as the old
/// body left them.
pub fn chase_camera_build_output_view(c: &mut Cpu, this: u32) -> R<()> {
    with_chase(c, this, |a| a.position[3] = FpuF32::ONE.0);
    let base = rdq4(c, ROT_BASE);
    let eye = chase_q(c, this, |a| a.position);
    let row3 = vmat_row(&base, eye);
    let start = [base[0], base[1], base[2], row3];
    let axis_q = rdq(c, MANUAL_AXIS);
    let pitch = -chase_f(c, this, |a| a.pitch);
    let (sin, cos) = sincos_call(c, pitch)?;
    let axis = rd_axis(c, ROT_PITCH_AXIS);
    let r1 = axis_angle_rows(axis, sin, cos);
    let s = [r1.rows[0], r1.rows[1], r1.rows[2], start[3]];
    let t = [start[0], start[1], start[2], axis_q];
    let p = [
        vmat_row(&s, t[0]),
        vmat_row(&s, t[1]),
        vmat_row(&s, t[2]),
        vmat_row(&s, t[3]),
    ];
    let heading = -chase_f(c, this, |a| a.heading);
    c.f[13] = r1.f13.0;
    let (sin, cos) = sincos_call(c, heading)?;
    let axis = rd_axis(c, WORLD_UP);
    let r2 = axis_angle_rows(axis, sin, cos);
    let s = [r2.rows[0], r2.rows[1], r2.rows[2], p[3]];
    let t = [p[0], p[1], p[2], axis_q];
    let m = [
        vmat_row(&s, t[0]),
        vmat_row(&s, t[1]),
        vmat_row(&s, t[2]),
        vmat_row(&s, t[3]),
    ];
    c.f[12] = r2.f12.0;
    c.f[13] = r2.f13.0;
    let (position, quat) = lend(c, 0x60, |c, buf| -> R<(V4, V4)> {
        for (i, row) in m.iter().enumerate() {
            wrq(c, buf + 0x10 * i as u32, *row);
        }
        ssx3_game_bx::matrix_math::call_to_pos_quat(c, buf + 0x40, buf)?;
        Ok((rdq(c, buf + 0x40), rdq(c, buf + 0x50)))
    })?;
    // The quaternion goes out with its x, y and z negated.
    let neg = |v: VuF32| VuF32(v.0 ^ 0x8000_0000);
    let q = [neg(quat[0]), neg(quat[1]), neg(quat[2]), quat[3]];
    with_chase(c, this, |a| {
        a.pose_p = q_lanes(position);
        a.pose_q = q_lanes(q);
    });
    Ok(())
}

/// The rows of the rotation matrix of the quaternion `q` as the VU0 macro code builds them
/// (`vf5 = 2q`, `vf6 = 2q * q`, `vf7 = 2q * w`, `vf8 = (2yz, 2zx, 2xy)` and the accumulator
/// sums in their order; the fourth row is `(0, 0, 0, 1)`).
fn quat_rows(q: V4) -> [V4; 4] {
    let [x, y, z, w] = q;
    let (zero, one) = (VuF32::ZERO, VuF32::ONE);
    let (x2, y2, z2) = (x + x, y + y, z + z);
    let sq = [x2 * x, y2 * y, z2 * z];
    let sw = [x2 * w, y2 * w, z2 * w];
    let c8 = [
        VuF32::madd(y2 * z, zero, zero),
        VuF32::madd(z2 * x, zero, zero),
        VuF32::madd(x2 * y, zero, zero),
    ];
    let m00 = VuF32::msub(one - sq[1], one, sq[2]);
    let m11 = VuF32::msub(one - sq[2], one, sq[0]);
    let m22 = VuF32::msub(one - sq[0], one, sq[1]);
    let m01 = VuF32::madd(zero + c8[2], one, sw[2]);
    let m12 = VuF32::madd(zero + c8[0], one, sw[0]);
    let m21 = VuF32::msub(zero + c8[0], one, sw[0]);
    let m02 = VuF32::msub(zero + c8[1], one, sw[1]);
    let m10 = VuF32::msub(zero + c8[2], one, sw[2]);
    let m20 = VuF32::madd(zero + c8[1], one, sw[1]);
    [
        [m00, m01, m02, zero],
        [m10, m11, m12, zero],
        [m20, m21, m22, zero],
        [zero, zero, zero, one],
    ]
}

/// The camera's view matrix at `this + 0x40` from its position (`+0x20`) and quaternion
/// (`+0x30`), as `SnapToDefaultChaseView` and `ComputeView` build it: the base view matrix
/// (`0x4c53a0`) times the quaternion's rotation, the translation row `(-position, 1)` times
/// that, and the forward vector (column z of the first three rows, w 0) at `+0x80`.
fn build_view_matrix(c: &mut Cpu, this: u32) {
    let base = rdq4(c, VIEW_BASE_MATRIX);
    let q = camera_base(c, this, |g| {
        for (i, row) in base.iter().enumerate() {
            g.view_matrix[4 * i..4 * i + 4].copy_from_slice(&q_lanes(*row));
        }
        lanes_q(g.orientation)
    });
    let rot = quat_rows(q);
    let m = [
        vmat_row(&base, rot[0]),
        vmat_row(&base, rot[1]),
        vmat_row(&base, rot[2]),
        vmat_row(&base, rot[3]),
    ];
    let (px, py, pz) = camera_base(c, this, |g| {
        for (i, row) in m.iter().enumerate() {
            g.view_matrix[4 * i..4 * i + 4].copy_from_slice(&q_lanes(*row));
        }
        (FpuF32(g.eye[0]), FpuF32(g.eye[1]), FpuF32(g.eye[2]))
    });
    let neg = [vu(-px), vu(-py), vu(-pz), VuF32::ONE];
    let row3 = vmat_row(&m, neg);
    camera_base(c, this, |g| {
        g.view_matrix[12..16].copy_from_slice(&q_lanes(row3));
        // The forward vector: column z of the first three rows.
        g.direction = [g.view_matrix[2], g.view_matrix[6], g.view_matrix[10], 0];
    });
}

/// `void GameCamera_SnapToDefaultChaseView(this, const Vec4* position, const Vec4* look)`
/// (0x15e050): build a throwaway default chase algorithm (`Default_3ChaseCameraAlgorithm`, on
/// the stack) looking from `position` at `look` (their w lanes forced to 1: the algorithm's
/// `+0x40` and `+0x20`), compute its angles (flag 1) and output view, and take its position and
/// orientation (`GetView`) as the camera's (`+0x20`, `+0x30`); then the camera's view matrix is
/// built from them ([`build_view_matrix`]) and the algorithm destroyed (flag 2).
///
/// The legacy algorithm/view ABI object is isolated in [`preview`]'s bridge; native
/// callers pass the two input vectors as Rust values.
pub fn game_camera_snap_to_default_chase_view(
    c: &mut Cpu,
    this: u32,
    position: u32,
    look: u32,
) -> R<()> {
    preview::from_addresses(c, this, position, look)
}

// --- The heading filter, the shake and the rider reset. ----------------------------------------

/// The heading filter of `ChaseCameraAlgorithm_UpdateChaseHeading`: the smoothed heading
/// (`last_cam_dir`), the last valid look direction (`last_direction_vel`), the filter's history
/// (`pid_input_history`: five angles, `pid_result_history`: five filtered values,
/// `pid_difference`: five errors, `pid_next_free_index`: the cursor, the gains `pid_proportion`,
/// `pid_error_history`, `pid_derivative`).
const PID_INPUT: u32 = 0x340;
const PID_RESULT: u32 = 0x354;
const PID_DIFFERENCE: u32 = 0x368;
const PID_INDEX: u32 = 0x37c;

/// The filter's word at byte offset `off` of the algorithm, when a named field holds it.
fn pid_at(a: &ChaseAlgorithm, off: u32) -> Option<u32> {
    let word = |base: u32, words: &[u32]| words.get(((off - base) / 4) as usize).copied();
    match off {
        PID_INPUT..=0x353 if off.is_multiple_of(4) => word(PID_INPUT, &a.pid_input_history),
        PID_RESULT..=0x367 if off.is_multiple_of(4) => word(PID_RESULT, &a.pid_result_history),
        PID_DIFFERENCE..=0x37b if off.is_multiple_of(4) => word(PID_DIFFERENCE, &a.pid_difference),
        PID_INDEX => Some(a.pid_next_free_index as u32),
        0x380 => Some(a.pid_proportion),
        0x384 => Some(a.pid_error_history),
        0x388 => Some(a.pid_derivative),
        _ => None,
    }
}

/// Store the filter's word at byte offset `off`; false when no named field holds it.
fn pid_put(a: &mut ChaseAlgorithm, off: u32, v: u32) -> bool {
    match off {
        PID_INPUT..=0x353 if off.is_multiple_of(4) => {
            a.pid_input_history[((off - PID_INPUT) / 4) as usize] = v
        }
        PID_RESULT..=0x367 if off.is_multiple_of(4) => {
            a.pid_result_history[((off - PID_RESULT) / 4) as usize] = v
        }
        PID_DIFFERENCE..=0x37b if off.is_multiple_of(4) => {
            a.pid_difference[((off - PID_DIFFERENCE) / 4) as usize] = v
        }
        PID_INDEX => a.pid_next_free_index = v as i32,
        0x380 => a.pid_proportion = v,
        0x384 => a.pid_error_history = v,
        0x388 => a.pid_derivative = v,
        _ => return false,
    }
    true
}

/// The filter's word `off` bytes into the algorithm; the cursor can address past the arrays
/// (the old body took whatever the address held), which reads the raw word.
fn pid_f(c: &mut Cpu, this: u32, off: u32) -> FpuF32 {
    match read_chase(c, this, |a| pid_at(a, off)) {
        Some(v) => FpuF32(v),
        None => rdf(c, this.wrapping_add(off)),
    }
}

fn pid_word(c: &mut Cpu, this: u32, off: u32) -> u32 {
    pid_f(c, this, off).0
}

fn set_pid(c: &mut Cpu, this: u32, off: u32, v: u32) {
    if !with_chase(c, this, |a| pid_put(a, off, v)) {
        wr32(c, this.wrapping_add(off), v);
    }
}

/// The gathered travel info: the speed (`+0x44`) and the normalised heading it gets (`+0x30`).
const INFO_SPEED: u32 = 0x44;
const INFO_OUT: u32 = 0x30;

/// `void ChaseCameraAlgorithm_UpdateChaseHeading(this, info)` (0x162c78): above the speed
/// `gp - 0x6ae0`, measure the angle between the smoothed heading and the rig's look direction
/// (virtual method at `+0x18` of the rig; a squared length below 1 keeps the last direction;
/// the angle is `pi/2 - asin(cos)`, zero when the product of the lengths is below
/// `gp - 0x6adc`), run it through the heading filter (history of five) and blend the heading
/// toward the travel direction `info->dir / speed` by the filtered share (rider states 0xb to
/// 0xd take the share's fourth root; at another game rate the share is the same per unit of
/// time, [`keep_per_tick`]). Always writes the normalised heading to `info->out`.
///
/// The rig fills its direction through a pointer: one lent quadword, read back at once.
pub fn chase_camera_update_chase_heading(c: &mut Cpu, this: u32, info: u32) -> R<()> {
    let min_speed = lit(c, 0x6ae0);
    let speed = rdf(c, info + INFO_SPEED);
    let heading = if min_speed.lt(speed) {
        update_heading(c, this, info)?
    } else {
        chase_q(c, this, |a| a.last_cam_dir)
    };
    let inv = VuF32::div(VuF32::ONE, vlength(heading));
    wrq(c, info + INFO_OUT, vscale(heading, inv));
    Ok(())
}

/// The fast path of [`chase_camera_update_chase_heading`]: returns the new heading (also stored
/// in `last_cam_dir`).
fn update_heading(c: &mut Cpu, this: u32, info: u32) -> R<V4> {
    let rig = chase_target(c, this);
    let mut dir = rig_quad(c, rig, 0x18)?;
    if fp(vdot(dir, dir)).lt(FpuF32::ONE) {
        dir = chase_q(c, this, |a| a.last_direction_vel);
    }
    let min_len = lit(c, 0x6adc);
    with_chase(c, this, |a| a.last_direction_vel = q_lanes(dir));
    let heading = chase_q(c, this, |a| a.last_cam_dir);
    let hh = fp(vdot(heading, heading));
    let last = chase_q(c, this, |a| a.last_direction_vel);
    let ll = fp(vdot(last, last));
    let len = (hh * ll).sqrt();
    let angle = if !len.lt(min_len) {
        let cos = fp(vdot(heading, last)).div(len);
        let m1 = FpuF32(0xbf80_0000);
        let arg = if m1.le(cos) { cos.min(FpuF32::ONE) } else { m1 };
        c.f[12] = arg.0;
        gcall(c, MATH_ASIN, NO_ARGS)?;
        let asin = FpuF32(c.f[0]);
        lit(c, 0x6ad8) - asin
    } else {
        FpuF32::ZERO
    };

    // The filter. The cursor can point past the arrays: the offsets are byte offsets from the
    // algorithm, each word a named field or, past them, a raw word.
    let one = FpuF32::ONE;
    let zero = FpuF32::ZERO;
    let idx = pid_word(c, this, PID_INDEX);
    let prev = (idx.wrapping_add(4) as i32).wrapping_rem(5);
    let dead = lit(c, 0x6ad4);
    let ang = (angle - dead).max(zero);
    let b_prev = pid_f(c, this, ((prev as u32) << 2).wrapping_add(PID_RESULT));
    let d = ang - b_prev;
    let mut sum = zero;
    for i in 0..5 {
        sum = sum + pid_f(c, this, PID_DIFFERENCE + 4 * i);
    }
    let idx = pid_word(c, this, PID_INDEX);
    let slot = (idx.wrapping_add(4) as i32).wrapping_rem(5);
    let (k0, k1, k2) = read_chase(c, this, |a| {
        (
            FpuF32(a.pid_proportion),
            FpuF32(a.pid_error_history),
            FpuF32(a.pid_derivative),
        )
    });
    let p0 = d * k0;
    let p1 = sum * k1;
    let a_slot = PID_INPUT.wrapping_add(idx << 2);
    let scale = lit(c, 0x6ad0);
    let val = b_prev + p0;
    let range = lit(c, 0x6acc);
    let val = val + p1;
    let base = lit(c, 0x6ac8);
    let a_prev = pid_f(c, this, PID_INPUT.wrapping_add((slot as u32) << 2));
    set_pid(c, this, a_slot, ang.0);
    let e = a_prev - ang;
    let idx = pid_word(c, this, PID_INDEX);
    let q = e * k2;
    let val = val + q;
    set_pid(c, this, PID_RESULT.wrapping_add(idx << 2), val.0);
    let err = ang - val;
    let x = val * scale;
    let idx = pid_word(c, this, PID_INDEX);
    let x = x.min(one);
    let x = x.max(zero);
    set_pid(c, this, PID_DIFFERENCE.wrapping_add(idx << 2), err.0);
    let om = (one - x) * range;
    let idx = pid_word(c, this, PID_INDEX);
    let next = (idx.wrapping_add(1) as i32).wrapping_rem(5);
    set_pid(c, this, PID_INDEX, next as u32);
    let owner = chase_target(c, this);
    let rider = target_rider(c, owner);
    let state = read_rider(c, rider, |r| r.ground_material) as u32;
    let mut s = om + base;
    if state.wrapping_sub(0xb) < 3 {
        s = s.sqrt().sqrt();
    }
    let s = keep_per_tick(c, s);

    // heading = heading * s + dir / speed * (1 - s).
    let speed = rdf(c, info + INFO_SPEED);
    let one_minus = one - s;
    let inv_speed = one.div(speed);
    let scaled = vscale(rdq(c, info + INFO_DIRECTION), vu(inv_speed));
    let kept = vscale(chase_q(c, this, |a| a.last_cam_dir), vu(s));
    let moved = vscale(scaled, vu(one_minus));
    let new_heading = vadd(kept, moved);
    with_chase(c, this, |a| a.last_cam_dir = q_lanes(new_heading));
    Ok(new_heading)
}

/// `void ChaseCameraAlgorithm_ApplyShake(this, int on, int near, float a, float b, float c)`
/// (0x165938): the shake state at `+0x254..+0x2b4` (`StartShake` fills it): two sets of three
/// slots (x, y, z), each slot a limit (`+0x254..+0x25c`, `+0x284..+0x28c`), the current offset
/// (`+0x260..`, `+0x290..`), the previous one (`+0x26c..`, `+0x29c..`) and a counter
/// (`+0x278..`, `+0x2a8..`), and the timer `+0x2b4`.
///
/// Turning it on (`on != 0`) clears the timer; turning it off while it was on (`+0x2ec`) starts
/// the timer at 2.0, which then falls by `gp - 0x68d0` per update (not below zero). With the
/// shake off and the timer spent nothing else happens. The first set's counters advance by
/// `gp - 0x68cc`; a slot whose counter passed its limit takes two draws: the previous offset
/// becomes the current one, the limit `a + b * u1` and a new offset `-amp + 2 amp * u2`, the
/// counter falls by the limit (`amp` is `c`, for z `c * (gp - 0x68c8)`; the second set at half
/// the amplitudes). Each slot's blend is the smoothstep of counter over limit (0 below zero, 1
/// beyond the limit); the three components are the sum of both sets'
/// `blend * current + (1 - blend) * previous`. The view's focus (`+0x20`) moves by that vector
/// times `timer / 2` (1 once the timer is spent) times a scale: 15, or, with `near`, the
/// distance to the eye (`+0x40`) times `gp - 0x68c4` when it is within 150.
pub fn chase_camera_algorithm_apply_shake(
    c: &mut Cpu,
    this: u32,
    on: u32,
    near: u32,
    a: FpuF32,
    b: FpuF32,
    amp: FpuF32,
) -> R<()> {
    let zero = FpuF32::ZERO;
    if on != 0 {
        set_shake(c, this, 0x2b4, 0);
    } else if read_chase(c, this, |a| a.shaking_last_frame) != 0 {
        set_shake(c, this, 0x2b4, fc(2.0).0);
    }
    let timer = shake_f(c, this, 0x2b4);
    with_chase(c, this, |a| a.shaking_last_frame = on as i32);
    if zero.lt(timer) {
        let dec = lit(c, 0x68d0);
        set_shake(c, this, 0x2b4, (timer - dec).max(zero).0);
    }
    let timer = shake_f(c, this, 0x2b4);
    let timer_scale = if zero.lt(timer) {
        timer * fc(0.5)
    } else {
        FpuF32::ONE
    };
    if on == 0 && !zero.lt(timer) {
        return Ok(());
    }

    // The first set's counters advance.
    let step = lit(c, 0x68cc);
    let t0 = shake_f(c, this, 0x278) + step;
    let t1 = shake_f(c, this, 0x27c) + step;
    let t2 = shake_f(c, this, 0x280) + step;
    set_shake(c, this, 0x278, t0.0);
    set_shake(c, this, 0x27c, t1.0);
    set_shake(c, this, 0x280, t2.0);

    // Slots: [limit, offset, previous offset, counter].
    let amp_z = amp * lit(c, 0x68c8);
    shake_slot(c, this, [0x254, 0x260, 0x26c, 0x278], a, b, amp)?;
    shake_slot(c, this, [0x258, 0x264, 0x270, 0x27c], a, b, amp)?;
    shake_slot(c, this, [0x25c, 0x268, 0x274, 0x280], a, b, amp_z)?;
    let half = fc(0.5);
    let a_h = a * half;
    let amp_h = amp * half;
    let b_h = b * half;
    let amp_z_h = amp_z * half;
    shake_slot(c, this, [0x284, 0x290, 0x29c, 0x2a8], a_h, b_h, amp_h)?;
    shake_slot(c, this, [0x288, 0x294, 0x2a0, 0x2ac], a_h, b_h, amp_h)?;
    shake_slot(c, this, [0x28c, 0x298, 0x2a4, 0x2b0], a_h, b_h, amp_z_h)?;

    // The blends and the offset.
    let w = [
        shake_blend(c, this, 0x278, 0x254),
        shake_blend(c, this, 0x27c, 0x258),
        shake_blend(c, this, 0x280, 0x25c),
        shake_blend(c, this, 0x2a8, 0x284),
        shake_blend(c, this, 0x2ac, 0x288),
        shake_blend(c, this, 0x2b0, 0x28c),
    ];
    let cur = [0x260, 0x264, 0x268, 0x290, 0x294, 0x298];
    let prev = [0x26c, 0x270, 0x274, 0x29c, 0x2a0, 0x2a4];
    let one = FpuF32::ONE;
    let mut part = [zero; 6];
    for i in 0..6 {
        let cur_v = shake_f(c, this, cur[i]);
        let prev_v = shake_f(c, this, prev[i]);
        part[i] = w[i] * cur_v + (one - w[i]) * prev_v;
    }
    let x = part[0] + part[3];
    let y = part[1] + part[4];
    let z = part[2] + part[5];
    let scale = if near == 0 {
        fc(15.0)
    } else {
        let (focus, eye) = read_chase(c, this, |a| (lanes_q(a.target_pos), lanes_q(a.position)));
        let d = vsub(focus, eye);
        let len = fp(vlength(d));
        if len.le(fc(150.0)) {
            len * lit(c, 0x68c4)
        } else {
            fc(15.0)
        }
    };
    let k = timer_scale * scale;
    let v = [vu(x), vu(y), vu(z), VuF32::ZERO];
    let off = vscale(v, vu(k));
    let pos = vadd(chase_q(c, this, |a| a.target_pos), off);
    with_chase(c, this, |a| a.target_pos = q_lanes(pos));
    Ok(())
}

/// One slot of the shake (`o` = limit, offset, previous offset, counter): once the counter has
/// passed the limit, two draws renew it (see [`chase_camera_algorithm_apply_shake`]).
fn shake_slot(c: &mut Cpu, this: u32, o: [u32; 4], a: FpuF32, b: FpuF32, amp: FpuF32) -> R<()> {
    let limit = shake_f(c, this, o[0]);
    let counter = shake_f(c, this, o[3]);
    if !limit.lt(counter) {
        return Ok(());
    }
    let u1 = rand_unit(c)?;
    let cur = shake_f(c, this, o[1]).0;
    set_shake(c, this, o[2], cur);
    let neg = -amp;
    let new_limit = a + b * u1;
    set_shake(c, this, o[0], new_limit.0);
    let u2 = rand_unit(c)?;
    let span = amp - neg;
    let counter = shake_f(c, this, o[3]);
    let limit = shake_f(c, this, o[0]);
    let scaled = span * u2;
    let rest = counter - limit;
    let value = neg + scaled;
    set_shake(c, this, o[3], rest.0);
    set_shake(c, this, o[1], value.0);
    Ok(())
}

/// The smoothstep `3x^2 - 2x^3` of `counter / limit` (0 for a negative counter, 1 beyond the
/// limit, at most 1).
fn shake_blend(c: &mut Cpu, this: u32, counter_off: u32, limit_off: u32) -> FpuF32 {
    let counter = shake_f(c, this, counter_off);
    let limit = shake_f(c, this, limit_off);
    let zero = FpuF32::ZERO;
    if !zero.le(counter) {
        return zero;
    }
    if !counter.le(limit) {
        return FpuF32::ONE;
    }
    let x = counter.div(limit);
    let two_x = x + x;
    let xx = x * x;
    let cubic = two_x * xx;
    let quad = xx * fc(3.0);
    let r = quad - cubic;
    if FpuF32::ONE.lt(r) { FpuF32::ONE } else { r }
}

/// `void ChaseCameraAlgorithm_ResetForRider(this, id)` (0x166c60): when the camera's rider is
/// `id`, re-initialise the algorithm from its rig (`+0x30`): the rig's quads (virtual methods at
/// `+0x20` and `+0x18`) give `A` (to `+0x80`, the focus offset) and `B` (to `+0x190`, with
/// `+0x100 = B` and its z cleared); the constants (the zero vector to `+0xc0`, `+0xd0`, `+0xe0`,
/// `+0x170`, 10.0, 1.0, 5000, -1, `gp - 0x68a0`, ...) and the algorithm's methods (13, 5 and 8
/// of its vtable) are applied in the old order, as the cross product `up x A` (to `+0xf0`),
/// `250 * A` (`+0x1a0`), the rig's fresh quad (`+0x1b0`) and twice it (`+0x1c0`) are stored.
/// The float left by method 13 goes to `+0x1d4`.
///
/// The rig fills its four outputs through pointers: lent quadwords, each read back once.
pub fn chase_camera_algorithm_reset_for_rider(c: &mut Cpu, this: u32, id: u32) -> R<()> {
    if !rider_matches(c, this, id)? {
        return Ok(());
    }
    let rig = chase_target(c, this);
    let a = rig_quad(c, rig, 0x20)?;
    let rig = chase_target(c, this);
    let b = rig_quad(c, rig, 0x18)?;
    let zero_q = lanes(c.bus.read128(WOBBLE_ZERO));
    with_chase(c, this, |s| {
        s.frames_since_handplant = 0x1388;
        s.seconds_since_handplant = fc(10.0).0;
        s.last_view_scalar = FpuF32::ONE.0;
        s.last_height = 0;
        s.doing_half_pipe_cam = 0;
        s.half_pipe_cam_initialized = 0;
        s.last_rail_move = zero_q;
        s.last_half_pipe_move = zero_q;
        s.last_half_pipe_dist_correction = zero_q;
        s.last_cam_dir = q_lanes(a);
    });
    gvcall(c, this, 0x10, 13, &NO_ARGS)?;
    let f0 = FpuF32(c.f[0]);
    let up = rdq(c, WORLD_UP);
    let cross = vcross(up, a);
    let k = lit(c, 0x68a0);
    let d = vscale(a, VuF32::from_f32(250.0));
    with_chase(c, this, |s| {
        s.last_drop = f0.0;
        s.extra_boost_dist = 0;
        s.last_boost_warp = 0;
        s.air_exit_smoothness = k.0;
        s.last_lookahead_skew = q_lanes(cross);
        s.hit_ground_since_air_func = 1;
        s.air_cam_setup_countdown = -1;
        s.vertical_jump_factor = FpuF32::ONE.0;
        s.last_camera_swing = 0;
        s.jiggle_frame_count = 0;
        s.boosting_last_frame = 0;
        s.air_spline_scalar = 0;
        s.applying_air_func = 0;
        s.last_crouch_factor = 0;
        s.last_target_crouch_factor = 0;
        s.last_air_position_delta = 0;
        s.last_air_target_delta = 0;
        s.last_full_air_position_delta = 0;
        s.last_full_air_target_delta = 0;
        s.view_cam_last_factor = 0;
        s.applying_full_air_func = 0;
        s.last_air_frame = 0;
        s.half_pipe_blend_out_time_left = 0;
        s.half_pipe_blend_out_last_look = zero_q;
        s.half_pipe_cross_blend_full_time = 0;
        s.half_pipe_cross_blend_time = 0;
        s.last_slow_velocity = q_lanes(b);
        s.slow_cam_enter_look = q_lanes(d);
        s.slow_cam_state = 1;
        s.slow_cam_blend = fc(0.5).0;
        s.last_horizontal_move_len = 0;
        s.last_enemy_pullback = 0;
    });
    let rig = chase_target(c, this);
    let e = rig_quad(c, rig, 0x20)?;
    with_chase(c, this, |s| {
        s.shaking_last_frame = 0;
        s.last_original_vel = q_lanes(e);
        s.shake[shake_ix(0x2b4)] = 0;
        s.last_handplant_rise = 0;
        s.do_snap = 0;
        s.steer_time = 0;
        s.pid_next_free_index = 0;
        s.pid_input_history = [0; 5];
        s.pid_result_history = [0; 5];
        s.pid_difference = [0; 5];
    });
    let rig = chase_target(c, this);
    let f = rig_quad(c, rig, 0x20)?;
    let g = vscale(f, VuF32::from_f32(2.0));
    with_chase(c, this, |s| {
        s.last_direction_vel = q_lanes(g);
        s.last_horizontal_vel = q_lanes(b);
        s.last_horizontal_vel[2] = 0;
    });
    gvcall(c, this, 0x10, 5, &NO_ARGS)?;
    gvcall(c, this, 0x10, 8, &[1])?;
    Ok(())
}

// --- The camera's view. ------------------------------------------------------------------------

/// `void GameCamera_ComputeView(this)` (0x15e668): the camera's view for this tick.
///
/// The position (`+0x20`) starts at the manual camera axis (`0x4ff130`) and the orientation
/// (`+0x30`) at `(0, 0, 0, 1)`. The current controller (`+0xa0`) keeps a list of algorithms
/// (head at `list + 0`, `list + 4` the count; a node is the algorithm at `+0`, its field-of-view
/// weight at `+4`, its blend weight at `+0xc` and the next node at `+0x14`).
///
/// With a single algorithm, or when the first one is the script algorithm (tag `+0xc` = 0x4a),
/// the algorithm's own view (virtual method at vtable offset `0x10`: position and orientation
/// into `this + 0x20` / `+0x30`) is used, and, when the chase controller (`+0xa8`) is the
/// current one, its eye (`+0x30` method: `+0xe0`) and focus (`+0x100`). With several, the
/// views of the algorithms heavier than `gp - 0x6c70` are blended into `+0x100` and `+0xe0` by
/// their running share `w / total`, and the default algorithm (`+0xc0`) computes its angles
/// (flag 1), output view and `GetView` as the camera's view. When the chase controller is the
/// current one the collision avoidance and shake run and the default algorithm's view (flag 0)
/// is the camera's.
///
/// Then the view matrix is built ([`build_view_matrix`]), the field-of-view words (`+0`, `+4`,
/// `+8`) are blended over the list by the nodes' `+4` weights, and clamped after the world
/// painter's view update (`+0x18` is the rider index: `0x2ed490`, `0x2ee3b8`): `+8` to
/// `[+0x10, camera08]` and the global at `gp + 0xa78`, `+0` to `[0, +0xc]`, `+4` to
/// `[+0x10, +0x14]`, `+8` again to `[+0x10, +0x14]`.
///
/// The algorithms fill their outputs through pointers: lent guest memory, read back at once.
pub fn game_camera_compute_view(c: &mut Cpu, this: u32) -> R<()> {
    let zero = FpuF32::ZERO;
    let one = FpuF32::ONE;
    let unit = [VuF32::ZERO, VuF32::ZERO, VuF32::ZERO, VuF32::ONE];
    let axis = lanes(c.bus.read128(MANUAL_AXIS));
    {
        let g = c.object::<GameCamera>(this);
        g.orientation = q_lanes(unit);
        g.eye = axis;
    }
    let ctrl = cam_word(c, this, |g| g.controller);
    let list = rd32(c, ctrl + 8);
    let count = rd32(c, list + 4);
    let head = rd32(c, list);
    let first = rd32(c, head);
    let single = count == 1 || read_algorithm_base(c, first, |b| b.algorithm_type) == 0x4a;
    let mut chase_view = false;
    if single {
        let [position, orientation] = alg_out::<2>(c, first, 0x10)?;
        let (current, chase) = cam_current_and_chase(c, this);
        {
            let g = c.object::<GameCamera>(this);
            g.orientation = q_lanes(orientation);
            g.eye = q_lanes(position);
        }
        if current == chase {
            set_cam_eye(c, this, position);
            let [eye] = alg_out::<1>(c, first, 0x30)?;
            set_cam_look_at(c, this, eye);
            chase_view = true;
        }
    } else {
        let zero_q = lanes_q(lanes(c.bus.read128(DEFAULT_LOOK_AT)));
        set_cam_look_at(c, this, zero_q);
        let zero_q = lanes_q(lanes(c.bus.read128(DEFAULT_LOOK_AT)));
        set_cam_eye(c, this, zero_q);
        let list = rd32(c, ctrl + 8);
        let mut node = rd32(c, list);
        if node != 0 {
            let min = lit(c, 0x6c70);
            let mut total = zero;
            let mut w = rdf(c, node + 0xc);
            loop {
                if min.lt(w) {
                    let alg = rd32(c, node);
                    total = total + w;
                    let t = w.div(total);
                    let [view, _] = alg_out::<2>(c, alg, 0x10)?;
                    let previous = cam_eye(c, this);
                    let inv = one - t;
                    let blended = vadd(vscale(view, vu(t)), vscale(previous, vu(inv)));
                    set_cam_eye(c, this, blended);
                    let alg = rd32(c, node);
                    let [eye] = alg_out::<1>(c, alg, 0x30)?;
                    let previous = cam_look_at(c, this);
                    let blended = vadd(vscale(eye, vu(t)), vscale(previous, vu(inv)));
                    set_cam_look_at(c, this, blended);
                }
                node = rd32(c, node + 0x14);
                if node == 0 {
                    break;
                }
                w = rdf(c, node + 0xc);
            }
        }
        let default = this + 0xc0;
        with_chase(c, default, |a| {
            a.target_pos[3] = one.0;
            a.position[3] = one.0;
        });
        gcall(c, COMPUTE_ANGLES, [default, 1])?;
        call_chase_camera_build_output_view(c, default)?;
        let [position, orientation] = get_view_call(c, default)?;
        {
            let g = c.object::<GameCamera>(this);
            g.eye = q_lanes(position);
            g.orientation = q_lanes(orientation);
        }
        chase_view = true;
    }
    if chase_view {
        let (current, chase) = cam_current_and_chase(c, this);
        if current == chase {
            let default = this + 0xc0;
            // The collision avoidance and the shake update read the typed camera.
            call_game_camera_avoid_collision(c, this)?;
            crate::chase_view::call_update_shake(c, this)?;
            crate::chase_view::call_compute_angles(c, default)?;
            call_chase_camera_build_output_view(c, default)?;
            let [position, orientation] = get_view_call(c, default)?;
            let g = c.object::<GameCamera>(this);
            g.eye = q_lanes(position);
            g.orientation = q_lanes(orientation);
        }
    }

    build_view_matrix(c, this);

    // The field-of-view words, blended over the list.
    {
        let g = c.object::<GameCamera>(this);
        g.fov = 0;
        g.near = 0;
        g.far = 0;
    }
    let ctrl = cam_word(c, this, |g| g.controller);
    let list = rd32(c, ctrl + 8);
    let mut node = rd32(c, list);
    if node != 0 {
        let mut total = zero;
        loop {
            let w = rdf(c, node + 4);
            if !w.eq_s(zero) {
                total = total + w;
                let alg = rd32(c, node);
                let f2 = cam_f(c, this, |g| g.fov);
                let f0 = FpuF32(read_algorithm_base(c, alg, |b| b.fov));
                let t = w.div(total);
                let f4 = cam_f(c, this, |g| g.near);
                let f5 = cam_f(c, this, |g| g.far);
                let inv = one - t;
                let blend0 = t * f0;
                let keep0 = inv * f2;
                let keep1 = inv * f4;
                let keep2 = inv * f5;
                c.object::<GameCamera>(this).fov = (blend0 + keep0).0;
                let alg = rd32(c, node);
                let a4 = FpuF32(read_algorithm_base(c, alg, |b| b.near));
                c.object::<GameCamera>(this).near = (t * a4 + keep1).0;
                let alg = rd32(c, node);
                let a8 = FpuF32(read_algorithm_base(c, alg, |b| b.far));
                c.object::<GameCamera>(this).far = (t * a8 + keep2).0;
            }
            node = rd32(c, node + 0x14);
            if node == 0 {
                break;
            }
        }
    }

    // The world painter's view, and the clamps.
    let index = cam_word(c, this, |g| g.view_index as u32);
    let eye = cam_q(c, this, |g| g.eye);
    c.f[12] = eye[0].0;
    c.f[13] = eye[1].0;
    c.f[14] = lit(c, 0x6c6c).0;
    gcall(c, WORLD_PAINTER_UPDATE_VIEW, [index.wrapping_add(6)])?;
    let index = cam_word(c, this, |g| g.view_index as u32);
    gcall(c, WORLD_PAINTER_GET_CAMERA, [index.wrapping_add(6)])?;
    let hi = FpuF32(c.f[0]);
    let low = cam_f(c, this, |g| g.min_near);
    let v8 = cam_f(c, this, |g| g.far);
    let clamped8 = if low.le(v8) { v8.min(hi) } else { low };
    let v0 = cam_f(c, this, |g| g.fov);
    c.object::<GameCamera>(this).far = clamped8.0;
    wrf(c, GP_BASE + 0xa78, clamped8);
    let hi0 = cam_f(c, this, |g| g.max_fov);
    let clamped0 = if zero.le(v0) { v0.min(hi0) } else { zero };
    let v4 = cam_f(c, this, |g| g.near);
    c.object::<GameCamera>(this).fov = clamped0.0;
    let hi4 = cam_f(c, this, |g| g.max_far);
    let clamped4 = if low.le(v4) { v4.min(hi4) } else { low };
    c.object::<GameCamera>(this).near = clamped4.0;
    let final8 = if low.le(clamped8) {
        clamped8.min(hi4)
    } else {
        low
    };
    c.object::<GameCamera>(this).far = final8.0;
    Ok(())
}

/// The camera's current controller and its chase controller.
fn cam_current_and_chase(c: &mut Cpu, this: u32) -> (u32, u32) {
    c.read_object::<GameCamera, _>(this, |g| (g.controller, g.chase_controller))
}

// Adapters of list 4.

/// Finish a function that returns a float and made calls.
fn done_f(c: &mut Cpu, ra: u64, r: R<FpuF32>) {
    if let Ok(v) = r {
        set_fret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_input_binding_eval_float(c: &mut Cpu) {
    adapt(c, e_input_binding_eval_float)
}

fn e_input_binding_eval_float(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(input_binding_eval_float(c, a.w(0), a.w(1))?))
}

fn a_mid_left_chase_camera_algorithm_get_tuning(c: &mut Cpu) {
    adapt(c, e_mid_left_chase_camera_algorithm_get_tuning)
}

fn e_mid_left_chase_camera_algorithm_get_tuning(c: &mut Cpu, a: &Args) -> Done {
    mid_left_chase_camera_algorithm_get_tuning(c, a.w(1));
    Ok(Out::VOID)
}

fn a_mid_left_chase_camera_reset_for_rider(c: &mut Cpu) {
    adapt(c, e_mid_left_chase_camera_reset_for_rider)
}

fn e_mid_left_chase_camera_reset_for_rider(c: &mut Cpu, a: &Args) -> Done {
    mid_left_chase_camera_reset_for_rider(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_chase_camera_check_distance_reset_wrapper(c: &mut Cpu) {
    adapt(c, e_chase_camera_check_distance_reset_wrapper)
}

fn e_chase_camera_check_distance_reset_wrapper(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(chase_camera_check_distance_reset_wrapper(
        c,
        a.w(0),
    )?))
}

fn a_chase_camera_algorithm_dtor(c: &mut Cpu) {
    adapt(c, e_chase_camera_algorithm_dtor)
}

fn e_chase_camera_algorithm_dtor(c: &mut Cpu, a: &Args) -> Done {
    chase_camera_algorithm_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_manual_chase_camera_algorithm_dtor(c: &mut Cpu) {
    adapt(c, e_manual_chase_camera_algorithm_dtor)
}

fn e_manual_chase_camera_algorithm_dtor(c: &mut Cpu, a: &Args) -> Done {
    manual_chase_camera_algorithm_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_chase_camera_algorithm_reset_for_rider(c: &mut Cpu) {
    adapt(c, e_chase_camera_algorithm_reset_for_rider)
}

fn e_chase_camera_algorithm_reset_for_rider(c: &mut Cpu, a: &Args) -> Done {
    chase_camera_algorithm_reset_for_rider(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_chase_camera_algorithm_rotate_by_pitch(c: &mut Cpu) {
    adapt(c, e_chase_camera_algorithm_rotate_by_pitch)
}

fn e_chase_camera_algorithm_rotate_by_pitch(c: &mut Cpu, a: &Args) -> Done {
    chase_camera_algorithm_rotate_by_pitch(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_chase_camera_build_output_view(c: &mut Cpu) {
    adapt(c, e_chase_camera_build_output_view)
}

fn e_chase_camera_build_output_view(c: &mut Cpu, a: &Args) -> Done {
    chase_camera_build_output_view(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_chase_camera_update_chase_heading(c: &mut Cpu) {
    adapt(c, e_chase_camera_update_chase_heading)
}

fn e_chase_camera_update_chase_heading(c: &mut Cpu, a: &Args) -> Done {
    chase_camera_update_chase_heading(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_game_camera_compute_view(c: &mut Cpu) {
    adapt(c, e_game_camera_compute_view)
}

fn e_game_camera_compute_view(c: &mut Cpu, a: &Args) -> Done {
    game_camera_compute_view(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_game_camera_update_stream_view(c: &mut Cpu) {
    adapt(c, e_game_camera_update_stream_view)
}

fn e_game_camera_update_stream_view(c: &mut Cpu, a: &Args) -> Done {
    game_camera_update_stream_view(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_rider_camera_target_v23(c: &mut Cpu) {
    adapt(c, e_rider_camera_target_v23)
}

fn e_rider_camera_target_v23(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(rider_camera_target_v23(c, a.w(0))?))
}

fn a_camera_wobble_init(c: &mut Cpu) {
    if c.pc != 0x0015_fff0 {
        let pc = c.pc;
        return c.jump_out(pc, 0x0015_fff0, 0x0016_0028);
    }
    let r = camera_wobble_init(c, arg(c, 0));
    set_ret(c, r);
    ret(c);
}

fn a_camera_wobble_update_target(c: &mut Cpu) {
    adapt(c, e_camera_wobble_update_target)
}

fn e_camera_wobble_update_target(c: &mut Cpu, a: &Args) -> Done {
    let amount = a.f(0);
    camera_wobble_update_target(c, a.w(0), amount)?;
    Ok(Out::VOID)
}

/// `WorldCacheStreamer_SetView(streamer, view, &centre, radius)`: the view's centre read from
/// `centre_at`, then moved there.
fn world_cache_streamer_set_view(
    c: &mut Cpu,
    streamer: u32,
    view: u32,
    centre_at: u32,
    radius: FpuF32,
) {
    let centre = rdq(c, centre_at);
    move_view(c, streamer, view, centre, radius);
}

fn a_world_cache_streamer_set_view(c: &mut Cpu) {
    let (streamer, view, centre_at) = (arg(c, 0), arg(c, 1), arg(c, 2));
    world_cache_streamer_set_view(c, streamer, view, centre_at, farg(c, 0));
    ret(c);
}

fn a_game_camera_ctor(c: &mut Cpu) {
    adapt(c, e_game_camera_ctor)
}

fn e_game_camera_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(game_camera_ctor(c, a.w(0), a.w(1))?))
}

fn a_game_camera_init(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (f12, f13, f14) = (farg(c, 0), farg(c, 1), farg(c, 2));
    let r = game_camera_init(c, arg(c, 0), arg(c, 1), f12, f13, f14);
    done_void(c, ra, r);
}

fn a_game_camera_snap_to_default_chase_view(c: &mut Cpu) {
    adapt(c, e_game_camera_snap_to_default_chase_view)
}

fn e_game_camera_snap_to_default_chase_view(c: &mut Cpu, a: &Args) -> Done {
    game_camera_snap_to_default_chase_view(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_chase_camera_algorithm_apply_shake(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (a, b, amp) = (farg(c, 0), farg(c, 1), farg(c, 2));
    let r = chase_camera_algorithm_apply_shake(c, arg(c, 0), arg(c, 1), arg(c, 2), a, b, amp);
    done_void(c, ra, r);
}

/// ManualCamController_SelectAlgorithm called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_manual_cam_controller_select_algorithm(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0015cf80;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_manual_cam_controller_select_algorithm)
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
        let r = manual_cam_controller_select_algorithm(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ManualCamAlgo_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_manual_cam_algo_ctor(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0015fd08;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_manual_cam_algo_ctor)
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
        let r = manual_cam_algo_ctor(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EditorCamAlgo_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_editor_cam_algo_ctor(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0015ffb0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_editor_cam_algo_ctor)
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
        let r = editor_cam_algo_ctor(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CameraWobble_Init called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_camera_wobble_init(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0015fff0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_camera_wobble_init)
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
        if c.pc != 0x0015_fff0 {
            let pc = c.pc;
            return c.jump_out(pc, 0x0015_fff0, 0x0016_0028);
        }
        let r = camera_wobble_init(c, x0);
        set_ret(c, r);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// GameCamera_AvoidCollision called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_game_camera_avoid_collision(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0015ee00;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_game_camera_avoid_collision)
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
        let r = game_camera_avoid_collision(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ChaseCamController_InitState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_chase_cam_controller_init_state(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00161950;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_chase_cam_controller_init_state)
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
        chase_cam_controller_init_state(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ChaseCamController_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_chase_cam_controller_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001619a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_chase_cam_controller_ctor)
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
        let r = chase_cam_controller_ctor(c, x0, x1, x2);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ChaseCamController_SetTarget called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_chase_cam_controller_set_target(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00161a60;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_chase_cam_controller_set_target)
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
        let r = chase_cam_controller_set_target(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ChaseCamController_ResetToDefault called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_chase_cam_reset_to_default(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00162170;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_chase_cam_reset_to_default)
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
        let r = chase_cam_reset_to_default(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderCameraAlgorithm_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_camera_algorithm_ctor(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001622b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_camera_algorithm_ctor)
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
        let r = rider_camera_algorithm_ctor(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ChaseCameraAlgorithm_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_chase_camera_algorithm_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00162458;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_chase_camera_algorithm_dtor)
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
        let r = chase_camera_algorithm_dtor(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ChaseCameraAlgorithm_UpdateChaseHeading called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_chase_camera_update_chase_heading(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00162c78;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_chase_camera_update_chase_heading)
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
        let r = chase_camera_update_chase_heading(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ChaseCameraAlgorithm_CheckDistanceReset_Wrapper called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_chase_camera_check_distance_reset_wrapper(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00166530;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_chase_camera_check_distance_reset_wrapper)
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
        let r = chase_camera_check_distance_reset_wrapper(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ChaseCameraAlgorithm_ResetForRider called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_chase_camera_algorithm_reset_for_rider(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00166c60;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_chase_camera_algorithm_reset_for_rider)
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
        let r = chase_camera_algorithm_reset_for_rider(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InputBinding_EvalFloat called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_input_binding_eval_float(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00320bf0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_input_binding_eval_float)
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
        let r = input_binding_eval_float(c, x0, x1);
        done_f(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ChaseCamController_StartPostRaceCamera called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_chase_cam_start_post_race_camera(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00162258;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_chase_cam_start_post_race_camera)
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
        let r = chase_cam_start_post_race_camera(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ChaseCameraAlgorithm_RotateByPitch called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_chase_camera_algorithm_rotate_by_pitch(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001668b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_chase_camera_algorithm_rotate_by_pitch)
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
        let r = chase_camera_algorithm_rotate_by_pitch(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ChaseCameraAlgorithm_BuildOutputView called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_chase_camera_build_output_view(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00166f90;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_chase_camera_build_output_view)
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
        let r = chase_camera_build_output_view(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// GameCamera_ResetAllChaseControllers called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_game_camera_reset_all_chase_controllers(
    c: &mut Cpu,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0015dc18;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_game_camera_reset_all_chase_controllers)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = game_camera_reset_all_chase_controllers(c);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CameraWobble_UpdateTarget called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_camera_wobble_update_target(
    c: &mut Cpu,
    x0: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00160028;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_camera_wobble_update_target)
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
        let amount = ssx3_game_base::ps2f::FpuF32(f0);
        let r = camera_wobble_update_target(c, x0, amount);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CameraWobble_UpdateRoll called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_camera_wobble_update_roll(
    c: &mut Cpu,
    x0: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00160130;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_camera_wobble_update_roll)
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
        let amount = ssx3_game_base::ps2f::FpuF32(f0);
        let r = camera_wobble_update_roll(c, x0, amount);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CameraWobble_GetOffset called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_camera_wobble_get_offset(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    f0: u32,
    f1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00160228;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_camera_wobble_get_offset)
    {
        c.f[12] = f0;
        c.f[13] = f1;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0],
        [f0, f1, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.f[13] = f1;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let (a, b) = (
            ssx3_game_base::ps2f::FpuF32(f0),
            ssx3_game_base::ps2f::FpuF32(f1),
        );
        let r = camera_wobble_get_offset(c, x0, x1, a, b);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RelativeChaseCameraAlgorithm_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_relative_chase_camera_algorithm_ctor(
    c: &mut Cpu,
    x0: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00160b70;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_relative_chase_camera_algorithm_ctor)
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
        let tuning = ssx3_game_base::ps2f::FpuF32(f0);
        let r = relative_chase_camera_algorithm_ctor(c, x0, tuning);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ChaseCamController_PushAlgorithm called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_chase_cam_controller_push_algorithm(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00161e58;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_chase_cam_controller_push_algorithm)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let weight = ssx3_game_base::ps2f::FpuF32(f0);
        let r = chase_cam_controller_push_algorithm(c, x0, x1, weight);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ChaseCameraAlgorithm_ApplyJumpCurves called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_chase_camera_algorithm_apply_jump_curves(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    f0: u32,
    f1: u32,
    f2: u32,
    f3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001635f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_chase_camera_algorithm_apply_jump_curves)
    {
        c.f[12] = f0;
        c.f[13] = f1;
        c.f[14] = f2;
        c.f[15] = f3;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0],
        [f0, f1, f2, f3],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.f[13] = f1;
    c.f[14] = f2;
    c.f[15] = f3;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let (f12, f13, f14, f15) = (
            ssx3_game_base::ps2f::FpuF32(f0),
            ssx3_game_base::ps2f::FpuF32(f1),
            ssx3_game_base::ps2f::FpuF32(f2),
            ssx3_game_base::ps2f::FpuF32(f3),
        );
        let r = chase_camera_algorithm_apply_jump_curves(c, x0, x1, f12, f13, f14, f15);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ChaseCameraAlgorithm_SmoothPitch called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_chase_camera_algorithm_smooth_pitch(
    c: &mut Cpu,
    x0: u32,
    f0: u32,
    f1: u32,
    f2: u32,
    f3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001662a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_chase_camera_algorithm_smooth_pitch)
    {
        c.f[12] = f0;
        c.f[13] = f1;
        c.f[14] = f2;
        c.f[15] = f3;
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, 0, 0, 0, 0, 0, 0, 0],
        [f0, f1, f2, f3],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.f[13] = f1;
    c.f[14] = f2;
    c.f[15] = f3;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let (x, y, z, w) = (
            ssx3_game_base::ps2f::FpuF32(f0),
            ssx3_game_base::ps2f::FpuF32(f1),
            ssx3_game_base::ps2f::FpuF32(f2),
            ssx3_game_base::ps2f::FpuF32(f3),
        );
        let r = chase_camera_algorithm_smooth_pitch(c, x0, x, y, z, w);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ChaseCameraAlgorithm_DefaultHeadingP called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_chase_camera_algorithm_default_heading_p(
    c: &mut Cpu,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00167d88;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_chase_camera_algorithm_default_heading_p)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let r = chase_camera_algorithm_default_heading_p(c);
        set_fret(c, r);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ChaseCameraAlgorithm_DefaultHeadingI called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_chase_camera_algorithm_default_heading_i(
    c: &mut Cpu,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00167d98;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_chase_camera_algorithm_default_heading_i)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let r = chase_camera_algorithm_default_heading_i(c);
        set_fret(c, r);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ChaseCameraAlgorithm_DefaultHeadingD called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_chase_camera_algorithm_default_heading_d(
    c: &mut Cpu,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00167da8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_chase_camera_algorithm_default_heading_d)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let r = chase_camera_algorithm_default_heading_d(c);
        set_fret(c, r);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ChaseCameraAlgorithm_ClearHeadingRing called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_chase_camera_algorithm_clear_heading_ring(
    c: &mut Cpu,
    x0: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00167db8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_chase_camera_algorithm_clear_heading_ring)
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
        let v = ssx3_game_base::ps2f::FpuF32(f0);
        chase_camera_algorithm_clear_heading_ring(c, x0, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CameraAlgorithm_DefaultFov called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_camera_algorithm_default_fov(
    c: &mut Cpu,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00167e30;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_camera_algorithm_default_fov)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let r = camera_algorithm_default_fov(c);
        set_fret(c, r);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0015_cf80,
        a_manual_cam_controller_select_algorithm,
        "ManualCamController_SelectAlgorithm",
    ),
    (
        0x0015_dc18,
        a_game_camera_reset_all_chase_controllers,
        "GameCamera_ResetAllChaseControllers",
    ),
    (0x0015_dd88, a_game_camera_dtor, "GameCamera_dtor"),
    (
        0x0015_ee00,
        a_game_camera_avoid_collision,
        "GameCamera_AvoidCollision",
    ),
    (
        0x0016_35f8,
        a_chase_camera_algorithm_apply_jump_curves,
        "ChaseCameraAlgorithm_ApplyJumpCurves",
    ),
    (
        0x0015_f598,
        a_rider_camera_target_get_orientation,
        "RiderCameraTarget_GetOrientation",
    ),
    (
        0x0015_f5f8,
        a_rider_camera_target_get_forward,
        "RiderCameraTarget_GetForward",
    ),
    (
        0x0015_f610,
        a_rider_camera_target_get_side,
        "RiderCameraTarget_GetSide",
    ),
    (
        0x0015_f628,
        a_rider_camera_target_get_up,
        "RiderCameraTarget_GetUp",
    ),
    (
        0x0015_f650,
        a_rider_camera_target_get_ground_normal,
        "RiderCameraTarget_GetGroundNormal",
    ),
    (
        0x0015_f668,
        a_rider_camera_target_get_prev_ground_normal,
        "RiderCameraTarget_GetPrevGroundNormal",
    ),
    (
        0x0015_f6b0,
        a_rider_camera_target_get_air_time_remaining,
        "RiderCameraTarget_GetAirTimeRemaining",
    ),
    (
        0x0015_f6c8,
        a_rider_camera_target_get_air_time_9c_remaining,
        "RiderCameraTarget_GetAirTime9cRemaining",
    ),
    (
        0x0015_f720,
        a_rider_camera_target_is_landing_predicted,
        "RiderCameraTarget_IsLandingPredicted",
    ),
    (
        0x0015_f938,
        a_manual_cam_algo_base_ctor,
        "ManualCamAlgoBase_ctor",
    ),
    (0x0015_fd08, a_manual_cam_algo_ctor, "ManualCamAlgo_ctor"),
    (0x0015_ffb0, a_editor_cam_algo_ctor, "EditorCamAlgo_ctor"),
    (
        0x0016_0130,
        a_camera_wobble_update_roll,
        "CameraWobble_UpdateRoll",
    ),
    (
        0x0016_0228,
        a_camera_wobble_get_offset,
        "CameraWobble_GetOffset",
    ),
    (
        0x0016_0438,
        a_manual_chase_camera_algorithm_ctor,
        "ManualChaseCameraAlgorithm_ctor",
    ),
    (
        0x0016_0760,
        a_matrix_chase_camera_algorithm_ctor,
        "MatrixChaseCameraAlgorithm_ctor",
    ),
    (
        0x0016_0ae8,
        a_matrix_chase_camera_algorithm_reset_for_rider,
        "MatrixChaseCameraAlgorithm_ResetForRider",
    ),
    (
        0x0016_0b70,
        a_relative_chase_camera_algorithm_ctor,
        "RelativeChaseCameraAlgorithm_ctor",
    ),
    (
        0x0016_0bf8,
        a_relative_chase_camera_algorithm_update,
        "RelativeChaseCameraAlgorithm_Update",
    ),
    (
        0x0016_0fd0,
        a_relative_chase_camera_algorithm_reset_for_rider,
        "RelativeChaseCameraAlgorithm_ResetForRider",
    ),
    (
        0x0016_1370,
        a_spline_camera_algorithm_dtor,
        "SplineCameraAlgorithm_dtor",
    ),
    (
        0x0016_1630,
        a_spline_camera_algorithm_reset_for_rider,
        "SplineCameraAlgorithm_ResetForRider",
    ),
    (
        0x0016_16a8,
        a_idle_chase_camera_algorithm_ctor,
        "IdleChaseCameraAlgorithm_ctor",
    ),
    (
        0x0016_1950,
        a_chase_cam_controller_init_state,
        "ChaseCamController_InitState",
    ),
    (
        0x0016_19a8,
        a_chase_cam_controller_ctor,
        "ChaseCamController_ctor",
    ),
    (
        0x0016_1a10,
        a_chase_cam_controller_dtor,
        "ChaseCamController_dtor",
    ),
    (
        0x0016_1a60,
        a_chase_cam_controller_set_target,
        "ChaseCamController_SetTarget",
    ),
    (
        0x0016_1e58,
        a_chase_cam_controller_push_algorithm,
        "ChaseCamController_PushAlgorithm",
    ),
    (
        0x0016_1ef0,
        a_chase_cam_controller_set_default_algorithm,
        "ChaseCamController_SetDefaultAlgorithm",
    ),
    (
        0x0016_1fa0,
        a_chase_cam_controller_begin_script_camera,
        "ChaseCamController_BeginScriptCamera",
    ),
    (
        0x0016_20d0,
        a_chase_cam_controller_clear_override,
        "ChaseCamController_ClearOverride",
    ),
    (
        0x0016_2170,
        a_chase_cam_reset_to_default,
        "ChaseCamController_ResetToDefault",
    ),
    (
        0x0016_21a8,
        a_chase_cam_controller_enter_spoke_mode,
        "ChaseCamController_EnterSpokeMode",
    ),
    (
        0x0016_2218,
        a_chase_cam_controller_exit_spoke_mode,
        "ChaseCamController_ExitSpokeMode",
    ),
    (
        0x0016_2258,
        a_chase_cam_start_post_race_camera,
        "ChaseCamController_StartPostRaceCamera",
    ),
    (
        0x0016_22b0,
        a_rider_camera_algorithm_ctor,
        "RiderCameraAlgorithm_ctor",
    ),
    (
        0x0016_56b0,
        a_chase_camera_start_shake,
        "ChaseCameraAlgorithm_StartShake",
    ),
    (
        0x0016_62a0,
        a_chase_camera_algorithm_smooth_pitch,
        "ChaseCameraAlgorithm_SmoothPitch",
    ),
    (
        0x0016_7d88,
        a_chase_camera_algorithm_default_heading_p,
        "ChaseCameraAlgorithm_DefaultHeadingP",
    ),
    (
        0x0016_7d98,
        a_chase_camera_algorithm_default_heading_i,
        "ChaseCameraAlgorithm_DefaultHeadingI",
    ),
    (
        0x0016_7da8,
        a_chase_camera_algorithm_default_heading_d,
        "ChaseCameraAlgorithm_DefaultHeadingD",
    ),
    (
        0x0016_7db8,
        a_chase_camera_algorithm_clear_heading_ring,
        "ChaseCameraAlgorithm_ClearHeadingRing",
    ),
    (
        0x0016_7e30,
        a_camera_algorithm_default_fov,
        "CameraAlgorithm_DefaultFov",
    ),
    (
        0x0016_7e40,
        a_camera_algorithm_get_look_at,
        "CameraAlgorithm_GetLookAt",
    ),
    (0x0016_7e68, a_camera_algorithm_tick, "CameraAlgorithm_Tick"),
    (
        0x0016_7fa0,
        a_rider_camera_algorithm_get_look_at,
        "RiderCameraAlgorithm_GetLookAt",
    ),
    (
        0x0016_82b8,
        a_lazy_chase_camera_algorithm_ctor,
        "LazyChaseCameraAlgorithm_ctor",
    ),
    (
        0x0016_8650,
        a_look_back_chase_camera_algorithm_ctor,
        "LookBackChaseCameraAlgorithm_ctor",
    ),
    (
        0x0016_8940,
        a_look_back_chase_camera_algorithm_reset_for_rider,
        "LookBackChaseCameraAlgorithm_ResetForRider",
    ),
    (
        0x0016_89c8,
        a_mid_right_chase_camera_algorithm_ctor,
        "MidRightChaseCameraAlgorithm_ctor",
    ),
    (
        0x0016_8a30,
        a_mid_right_chase_camera_algorithm_get_eye_drop,
        "MidRightChaseCameraAlgorithm_GetEyeDrop",
    ),
    (
        0x0016_8a40,
        a_mid_right_chase_camera_algorithm_get_tuning,
        "MidRightChaseCameraAlgorithm_GetTuning",
    ),
    (
        0x0016_8c50,
        a_mid_right_chase_camera_algorithm_reset_for_rider,
        "MidRightChaseCameraAlgorithm_ResetForRider",
    ),
    (
        0x0016_8cd8,
        a_mid_left_chase_camera_algorithm_ctor,
        "MidLeftChaseCameraAlgorithm_ctor",
    ),
    (
        0x0016_8d40,
        a_mid_left_chase_camera_algorithm_get_eye_drop,
        "MidLeftChaseCameraAlgorithm_GetEyeDrop",
    ),
    (
        0x0016_8d50,
        a_mid_left_chase_camera_algorithm_get_tuning,
        "MidLeftChaseCameraAlgorithm_GetTuning",
    ),
    (
        0x0016_8f60,
        a_mid_left_chase_camera_reset_for_rider,
        "MidLeftChaseCameraAlgorithm_ResetForRider",
    ),
    (
        0x0032_0bf0,
        a_input_binding_eval_float,
        "InputBinding_EvalFloat",
    ),
    (
        0x0016_5938,
        a_chase_camera_algorithm_apply_shake,
        "ChaseCameraAlgorithm_ApplyShake",
    ),
    (
        0x0016_68b8,
        a_chase_camera_algorithm_rotate_by_pitch,
        "ChaseCameraAlgorithm_RotateByPitch",
    ),
    (
        0x0016_6f90,
        a_chase_camera_build_output_view,
        "ChaseCameraAlgorithm_BuildOutputView",
    ),
    (
        0x0016_2c78,
        a_chase_camera_update_chase_heading,
        "ChaseCameraAlgorithm_UpdateChaseHeading",
    ),
    (
        0x0015_ec98,
        a_game_camera_update_stream_view,
        "GameCamera_UpdateStreamView",
    ),
    (
        0x003a_9658,
        a_world_cache_streamer_set_view,
        "cWorldCache_StreamerSetView",
    ),
    (
        0x0016_6530,
        a_chase_camera_check_distance_reset_wrapper,
        "ChaseCameraAlgorithm_CheckDistanceReset_Wrapper",
    ),
    (
        0x0015_f780,
        a_rider_camera_target_v23,
        "RiderCameraTarget_v23",
    ),
    (
        0x0015_e668,
        a_game_camera_compute_view,
        "GameCamera_ComputeView",
    ),
    (
        0x0016_0028,
        a_camera_wobble_update_target,
        "CameraWobble_UpdateTarget",
    ),
    (
        0x0016_6c60,
        a_chase_camera_algorithm_reset_for_rider,
        "ChaseCameraAlgorithm_ResetForRider",
    ),
    (
        0x0015_e050,
        a_game_camera_snap_to_default_chase_view,
        "GameCamera_SnapToDefaultChaseView",
    ),
    (
        0x0016_2458,
        a_chase_camera_algorithm_dtor,
        "ChaseCameraAlgorithm_dtor",
    ),
    (0x0015_dc70, a_game_camera_ctor, "GameCamera_ctor"),
    (0x0015_de60, a_game_camera_init, "GameCamera_Init"),
    (0x0015_fff0, a_camera_wobble_init, "CameraWobble_Init"),
    (
        0x0016_0478,
        a_manual_chase_camera_algorithm_dtor,
        "ManualChaseCameraAlgorithm_dtor",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::hold_live;
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::camera_target::RiderCameraTarget;
    use ssx3_game_base::difftest::Portable as _;
    use ssx3_game_base::race::Rider;
    use ssx3_game_base::view_man::GameViewMan;
    use ssx3_game_base::world::World;
    // The chase algorithm's old byte offsets, for the fixtures that write the block raw.
    const CA_POS: u32 = 0x20;
    const CA_VEL: u32 = 0x40;
    const CA_RIG: u32 = 0x30;
    const CA_JUMP_BLEND: u32 = 0x1f4;
    const CA_LAND_BLEND: u32 = 0x1f8;
    const CA_JUMP_SCALE: u32 = 0x1fc;
    const CA_AMPLITUDE: u32 = 0x200;
    const CA_JUMP_VEL_X: u32 = 0x20c;
    const CA_JUMP_VEL_Y: u32 = 0x210;
    const CA_CURVE_T: u32 = 0x218;
    const CA_LAND_VEL_X: u32 = 0x21c;
    const CA_LAND_VEL_Y: u32 = 0x220;
    const CA_VERTICAL_VEL: u32 = 0x224;
    const CA_TIME: u32 = 0x228;
    const CA_AIRBORNE: u32 = 0x2d0;
    const CA_APPLYING: u32 = 0x2e0;
    const CA_LANDING: u32 = 0x2e4;
    const CA_JUMP_READY: u32 = 0x2e8;
    const STATE_AIR_TIME: u32 = 0x98;
    const STATE_AIR_TIME_9C: u32 = 0x9c;
    const STATE_AIR_LIMIT: u32 = 0xa0;
    const STATE_SURFACE: u32 = 0xac;
    use crate::difftest::{DATA, GAME_GP, Rng, fill, put_vec};

    const SEEDS: u32 = 200;
    /// The gate word of the fakes (the real bodies run when it is off) and where the wrappers
    /// store `v0` and `f0`.
    const GATE: u32 = DATA + 0x7f00;
    const MAGIC: u32 = 0xca31_0001;
    const RES: u32 = DATA + 0x7f10;
    const RESF: u32 = DATA + 0x7f14;
    /// `Rand_NextMain`: call counter and the script of its answers.
    const RAND_N: u32 = DATA + 0x7e00;
    const RAND_SCRIPT: u32 = DATA + 0x7e10;
    /// `Nash_FindClosestContact`: call counter, the fractions it answers by call index and the
    /// normal it writes into the contact record on a hit (one quad per call index).
    const NASH_N: u32 = DATA + 0x7e40;
    const NASH_T: u32 = DATA + 0x7e50;
    const NASH_NORMAL: u32 = DATA + 0x7e80;
    /// What the other fakes answer: the script camera test, the default field of view, and the
    /// rig's landed test, jump progress, landing progress and air factor.
    const ANS_ACTIVE: u32 = DATA + 0x7ec0;
    const ANS_FOV: u32 = DATA + 0x7ec4;
    const ANS_LANDED: u32 = DATA + 0x7ed0;
    const ANS_JUMP: u32 = DATA + 0x7ed4;
    const ANS_LAND: u32 = DATA + 0x7ed8;
    const ANS_AIR: u32 = DATA + 0x7edc;
    /// The camera / chase algorithm / jitterer / constructed object, the chase set-up, the rig
    /// and its vtable.
    const OBJ: u32 = DATA + 0x1000;
    const INFO: u32 = DATA + 0x1800;
    const RIG: u32 = DATA + 0x1900;
    const RVT: u32 = DATA + 0x1a00;
    /// The application chain, the camera object with its two controllers, the destructor's
    /// controller objects and their vtable.
    const APP: u32 = DATA + 0x2000;
    const GAME: u32 = DATA + 0x2100;
    const CAMS: u32 = DATA + 0x2200;
    const CTL1: u32 = DATA + 0x2300;
    const CTL2: u32 = DATA + 0x2400;
    const SUB: u32 = DATA + 0x2600;
    const VT: u32 = DATA + 0x2800;
    /// The output quad, the rider camera target, its rider and the rider's state.
    const OUT: u32 = DATA + 0x3000;
    const RIDER_STATE: u32 = 0x788;
    const TARGET: u32 = DATA + 0x3100;
    const RIDER: u32 = DATA + 0x3200;
    const STATE: u32 = DATA + 0x4100;
    /// The collision world pointer the fixtures hand out.
    const WORLD: u32 = DATA + 0x5000;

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

    /// A float in [-range, range).
    fn rn(r: &mut Rng, range: f32) -> f32 {
        f32::from_bits(r.f32(range))
    }

    fn rq(c: &mut Cpu, r: &mut Rng, a: u32) {
        let v = [rf(r), rf(r), rf(r), rf(r)];
        put_vec(c, a, v);
    }

    fn put_f(c: &mut Cpu, a: u32, v: f32) {
        c.bus.write32(a, v.to_bits());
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

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0xca31_0000 ^ entry as u64, 0);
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
        fake_set_algorithm s01 OVERRIDE_0015CF28 f_0015cf28__generated |c| answer(c, 0);
        fake_reset_state s01 OVERRIDE_00162138 f_00162138__generated |c| answer(c, 0);
        fake_clear_algorithms s01 OVERRIDE_0015CD60 f_0015cd60__generated |c| answer(c, 0);
        fake_default3_dtor s02 OVERRIDE_00176DA8 f_00176da8__generated |c| answer(c, 0);
        fake_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| answer(c, 0);
        fake_default_fov s02 OVERRIDE_00167E30 f_00167e30__generated |c| {
            let v = c.bus.read32(ANS_FOV);
            answer_f(c, v)
        };
        fake_manual_base s01 OVERRIDE_0015F938 f_0015f938__generated |c| answer(c, 0);
        fake_chase_ctor s01 OVERRIDE_00162318 f_00162318__generated |c| answer(c, 0);
        fake_rand s10 OVERRIDE_003177F0 f_003177f0__generated |c| {
            let n = c.bus.read32(RAND_N);
            c.bus.write32(RAND_N, n + 1);
            let v = c.bus.read32(RAND_SCRIPT + 4 * (n % 8));
            answer(c, v)
        };
        fake_cos s10 OVERRIDE_0031C040 f_0031c040__generated |c| {
            let x = FpuF32(c.f[12]);
            answer_f(c, (x * fc(0.5) + fc(0.25)).0)
        };
        fake_sin s10 OVERRIDE_0031BF60 f_0031bf60__generated |c| {
            let x = FpuF32(c.f[12]);
            answer_f(c, (x * fc(0.75) - fc(0.125)).0)
        };
        fake_segment s11 OVERRIDE_0032E100 f_0032e100__generated |c| answer(c, 0);
        fake_find s11 OVERRIDE_00336850 f_00336850__generated |c| {
            let n = c.bus.read32(NASH_N);
            c.bus.write32(NASH_N, n + 1);
            let t = c.bus.read32(NASH_T + 4 * (n & 3));
            if FpuF32::ZERO.lt(FpuF32(t)) {
                let q = c.bus.read128(NASH_NORMAL + 16 * (n & 3));
                let hit = c.g[A2][0] as u32;
                c.bus.write128(hit + 0x10, q);
            }
            answer_f(c, t)
        };
        fake_active s01 OVERRIDE_0015D020 f_0015d020__generated |c| {
            let v = c.bus.read32(ANS_ACTIVE);
            answer(c, v)
        };
        fake_spline_init s10 OVERRIDE_0031D700 f_0031d700__generated |c| answer(c, 0);
        fake_spline_add s10 OVERRIDE_0031D7E0 f_0031d7e0__generated |c| answer(c, 0);
        fake_spline_eval s10 OVERRIDE_0031DEE0 f_0031dee0__generated |c| {
            let x = FpuF32(c.f[12]);
            answer_f(c, (x * fc(0.75) + fc(0.125)).0)
        };
        fake_check s02 OVERRIDE_00168150 f_00168150__generated |c| answer(c, 0);
        fake_rig_landed s01 OVERRIDE_0015F6A0 f_0015f6a0__generated |c| {
            let v = c.bus.read32(ANS_LANDED);
            answer(c, v)
        };
        fake_rig_jump s01 OVERRIDE_0015F700 f_0015f700__generated |c| {
            let v = c.bus.read32(ANS_JUMP);
            answer_f(c, v)
        };
        fake_rig_land s01 OVERRIDE_0015F710 f_0015f710__generated |c| {
            let v = c.bus.read32(ANS_LAND);
            answer_f(c, v)
        };
        fake_rig_air s01 OVERRIDE_0015F6E0 f_0015f6e0__generated |c| {
            let v = c.bus.read32(ANS_AIR);
            answer_f(c, v)
        };
    }

    /// The application chain `gp - 0x848 -> APP -> GAME` with the world and the camera object.
    fn app_chain(c: &mut Cpu, cameras: u32) {
        put32(c, GAME_GP - 0x848, APP);
        put32(c, APP + APP_GAME, GAME);
        put32(c, GAME + GAME_WORLD, WORLD);
        put32(c, GAME + GAME_CAMERAS, cameras);
    }

    // --- The controller and the camera. ----------------------------------------------------------

    /// Message 0x50, 0x51 (each switches) and others (nothing).
    #[test]
    fn select_algorithm_boundary() {
        run(
            a_manual_cam_controller_select_algorithm,
            0x0015_cf80,
            SEEDS,
            &|c, r, _| {
                arm(c);
                let (a, b) = (r.next_u32(), r.next_u32());
                put32(c, OBJ + 0x1c, a);
                put32(c, OBJ + 0x18, b);
                let msg = pick(r, &[0x50, 0x51, 0x52, 0, 0x4f, 0xffff_ffff]);
                args(c, &[OBJ, msg]);
            },
        );
    }

    /// No camera object, one, two and more controllers (and a negative count).
    #[test]
    fn reset_all_chase_controllers_boundary() {
        run(
            a_game_camera_reset_all_chase_controllers,
            0x0015_dc18,
            SEEDS,
            &|c, r, _| {
                arm(c);
                let cameras = pick(r, &[CAMS, CAMS, CAMS, 0]);
                app_chain(c, cameras);
                let count = pick(r, &[0, 1, 2, 3, 0xffff_ffff]);
                put32(c, CAMS, count);
                put32(c, CAMS + 4, CTL1);
                put32(c, CAMS + 8, CTL2);
                let (a, b) = (r.next_u32(), r.next_u32());
                put32(c, CTL1 + 0xa8, a);
                put32(c, CTL2 + 0xa8, b);
                // Half the seeds: the view manager is a live typed object with wrong bytes
                // behind it.
                if cameras != 0 && r.next_u32() % 2 == 1 {
                    crate::difftest::adopt_stale::<GameViewMan>(c, CAMS);
                }
            },
        );
    }

    /// The three controllers present or absent (null), the free flag set or not.
    #[test]
    fn dtor_boundary() {
        run(a_game_camera_dtor, 0x0015_dd88, SEEDS, &|c, r, _| {
            arm(c);
            let delta = (r.next_u32() as i16 as i32 & !3) as u32;
            c.bus.write16(VT + 8, delta as u16);
            put32(c, VT + 0xc, fakes::FAKE);
            for (i, off) in [CAM_CONTROLLER_A, CAM_CONTROLLER_B, CAM_CONTROLLER_C]
                .into_iter()
                .enumerate()
            {
                let obj = SUB + 0x40 * i as u32;
                put32(c, obj + 0x14, VT);
                let p = pick(r, &[obj, obj, 0]);
                put32(c, OBJ + off, p);
            }
            let flags = pick(r, &[0, 1, 2, 3, 0x1_0000, 0x1_0001]);
            args(c, &[OBJ, flags]);
        });
    }

    // --- The rider camera target's getters. -------------------------------------------------------

    /// Half the seeds: the rider camera target at `at` is a live typed object with wrong bytes
    /// behind its rider word (after the fixture's last write to it).
    fn live_target(c: &mut Cpu, r: &mut Rng, at: u32) {
        crate::difftest::maybe_stale::<RiderCameraTarget>(c, r, at);
    }

    macro_rules! quad_test {
        ($test:ident, $addr:expr, $gen:ident, $adapter:ident, $off:expr) => {
            #[test]
            fn $test() {
                store_v0!(t, $adapter);
                run(t, $addr, SEEDS, &|c, r, _| {
                    put32(c, TARGET + TARGET_RIDER, RIDER);
                    rq(c, r, RIDER + $off);
                    rq(c, r, OUT);
                    args(c, &[OUT, TARGET]);
                    live_target(c, r, TARGET);
                });
            }
        };
    }

    quad_test!(
        get_orientation_boundary,
        0x0015_f598,
        f_0015f598__generated,
        a_rider_camera_target_get_orientation,
        0x120
    );
    quad_test!(
        get_forward_boundary,
        0x0015_f5f8,
        f_0015f5f8__generated,
        a_rider_camera_target_get_forward,
        0x1b0
    );
    quad_test!(
        get_side_boundary,
        0x0015_f610,
        f_0015f610__generated,
        a_rider_camera_target_get_side,
        0x1a0
    );
    quad_test!(
        get_up_boundary,
        0x0015_f628,
        f_0015f628__generated,
        a_rider_camera_target_get_up,
        0x1c0
    );
    quad_test!(
        get_ground_normal_boundary,
        0x0015_f650,
        f_0015f650__generated,
        a_rider_camera_target_get_ground_normal,
        0x370
    );
    quad_test!(
        get_prev_ground_normal_boundary,
        0x0015_f668,
        f_0015f668__generated,
        a_rider_camera_target_get_prev_ground_normal,
        0x380
    );

    /// The state chain: the target's rider, the rider's state with the timers and limit.
    fn state_chain(c: &mut Cpu, r: &mut Rng) {
        put32(c, TARGET + TARGET_RIDER, RIDER);
        put32(c, RIDER + RIDER_STATE, STATE);
        let (a, b, d) = (rf(r), rf(r), rf(r));
        put32(c, STATE + STATE_AIR_TIME, a);
        put32(c, STATE + STATE_AIR_TIME_9C, b);
        put32(c, STATE + STATE_AIR_LIMIT, d);
        let s = pick(r, &[0, 1, 2, 3, 4, 0xffff_ffff]);
        put32(c, STATE + STATE_SURFACE, s);
        args(c, &[TARGET]);
        live_target(c, r, TARGET);
    }

    #[test]
    fn get_air_time_remaining_boundary() {
        store_f0!(t, a_rider_camera_target_get_air_time_remaining);
        run(t, 0x0015_f6b0, SEEDS, &|c, r, _| state_chain(c, r));
    }

    #[test]
    fn get_air_time_9c_remaining_boundary() {
        store_f0!(t, a_rider_camera_target_get_air_time_9c_remaining);
        run(t, 0x0015_f6c8, SEEDS, &|c, r, _| state_chain(c, r));
    }

    /// The surface state 1, 3 (landing) and others.
    #[test]
    fn is_landing_predicted_boundary() {
        store_v0!(t, a_rider_camera_target_is_landing_predicted);
        run(t, 0x0015_f720, SEEDS, &|c, r, _| state_chain(c, r));
    }

    // --- The constructors. -----------------------------------------------------------------------

    /// The object is pre-filled with garbage so that every store shows; the field of view comes
    /// from the faked `CameraAlgorithm_DefaultFov`.
    #[test]
    fn manual_cam_algo_base_ctor_boundary() {
        store_v0!(t, a_manual_cam_algo_base_ctor);
        run(t, 0x0015_f938, SEEDS, &|c, r, _| {
            arm(c);
            fill(c, r, OBJ, 0x20);
            let (fov, third) = (rf(r), rf(r));
            put32(c, ANS_FOV, fov);
            put32(c, GAME_GP - 0x6c48, third);
            rq(c, r, MANUAL_AXIS);
            args(c, &[OBJ]);
        });
    }

    macro_rules! ctor_test {
        ($test:ident, $addr:expr, $gen:ident, $adapter:ident) => {
            #[test]
            fn $test() {
                store_v0!(t, $adapter);
                run(t, $addr, SEEDS, &|c, r, _| {
                    arm(c);
                    fill(c, r, OBJ, 0x20);
                    args(c, &[OBJ]);
                });
            }
        };
    }

    ctor_test!(
        manual_cam_algo_ctor_boundary,
        0x0015_fd08,
        f_0015fd08__generated,
        a_manual_cam_algo_ctor
    );
    ctor_test!(
        editor_cam_algo_ctor_boundary,
        0x0015_ffb0,
        f_0015ffb0__generated,
        a_editor_cam_algo_ctor
    );
    ctor_test!(
        manual_chase_camera_algorithm_ctor_boundary,
        0x0016_0438,
        f_00160438__generated,
        a_manual_chase_camera_algorithm_ctor
    );

    // --- The roll jitterer. -----------------------------------------------------------------------

    /// A zero or negative-zero amount (clear), an amount with the timer below, at and above the
    /// period (timer step, or new targets drawn: the rand script makes the first two draws
    /// random, then alternates the extremes, so the loop ends within a few rounds).
    #[test]
    fn wobble_update_roll_boundary() {
        run(
            a_camera_wobble_update_roll,
            0x0016_0130,
            SEEDS,
            &|c, r, _| {
                arm(c);
                fill(c, r, OBJ, 0x20);
                let (next, cur) = (rf(r), pickf(r, &[-1.0, -0.5, 0.0, 0.5, 1.0]));
                put32(c, OBJ + WB_NEXT, next);
                put32(c, OBJ + WB_CUR, cur);
                let timer = pickf(r, &[0.0, 0.5, 1.0, 2.0, 100.0]);
                let period = pickf(r, &[0.0, 1.0, 1.5, 3.0]);
                put32(c, OBJ + WB_TIMER, timer);
                put32(c, OBJ + WB_PERIOD, period);
                put32(c, GAME_GP - 0x6c20, 0x3c88_8889);
                put32(c, RAND_N, 0);
                for i in 0..8u32 {
                    let v = if i < 2 {
                        pick(
                            r,
                            &[0, 0x20_0000, 0x40_0000, 0x60_0000, 0x7f_ffff, 0xffff_ffff],
                        )
                    } else if i % 2 == 0 {
                        0
                    } else {
                        0x7f_ffff
                    };
                    put32(c, RAND_SCRIPT + 4 * i, v);
                }
                let _amount2 = rf(r);
                let _amount3 = rf(r);
                let amount = pick(
                    r,
                    &[0, 0x8000_0000, _amount2, _amount3, 0x3f00_0000, 0xbf80_0000],
                );
                c.f[12] = amount;
                args(c, &[OBJ]);
            },
        );
    }

    /// No amount (the zero offset) and an amount; the sin and cos fakes answer from their
    /// argument; the object's float fields are ordinary and edge values.
    #[test]
    fn wobble_get_offset_boundary() {
        store_v0!(t, a_camera_wobble_get_offset);
        run(t, 0x0016_0228, SEEDS, &|c, r, _| {
            arm(c);
            fill(c, r, OBJ, 0x20);
            for off in [0x0, 0x4, 0xc, 0x10, 0x20] {
                let v = rf(r);
                put32(c, OBJ + off, v);
            }
            let _amount2 = rf(r);
            let _amount3 = rf(r);
            let _amount4 = rf(r);
            let amount = pick(r, &[0, 0x8000_0000, _amount2, _amount3, _amount4]);
            put32(c, OBJ + 0x18, amount);
            let _range1 = rf(r);
            let _range2 = rf(r);
            let range = pick(r, &[0, _range1, _range2]);
            put32(c, OBJ + 0x28, range);
            rq(c, r, WOBBLE_ZERO);
            rq(c, r, OUT);
            let (a, b) = (rf(r), rf(r));
            c.f[12] = a;
            c.f[13] = b;
            args(c, &[OUT, OBJ]);
        });
    }

    // --- The collision avoidance. -----------------------------------------------------------------

    /// The camera for the collision avoidance: geometry (look-at, eye, normals), lift, the
    /// script camera's state and the fakes' answers (contact fractions and normals, the script
    /// camera test).
    fn avoid_fixture(c: &mut Cpu, r: &mut Rng) {
        arm(c);
        app_chain(c, 0);
        fill(c, r, OBJ, 0x140);
        put_vec(c, WORLD_UP, [0, 0, 0x3f80_0000, 0]);
        let _side1 = rf(r);
        let side = pick(r, &[0x3f80_0000, _side1]);
        put_vec(c, WORLD_SIDE, [side, 0, 0, 0]);
        put_f(c, GAME_GP - 0x6c58, 0.05);
        let keep = pickf(r, &[0.97, 0.5, 1.0]);
        put32(c, GAME_GP - 0x6c54, keep);
        let target = [rn(r, 500.0), rn(r, 500.0), rn(r, 500.0)];
        let eye = [rn(r, 500.0), rn(r, 500.0), rn(r, 500.0)];
        put_vec(
            c,
            OBJ + CAM_LOOK_AT,
            [
                target[0].to_bits(),
                target[1].to_bits(),
                target[2].to_bits(),
                0,
            ],
        );
        put_vec(
            c,
            OBJ + CAM_EYE,
            [eye[0].to_bits(), eye[1].to_bits(), eye[2].to_bits(), 0],
        );
        let lift = pickf(r, &[0.0, 10.0, -10.0, 100.0]);
        put32(c, OBJ + CAM_LIFT, lift);
        rq(c, r, OBJ + CAM_CONTACT_NORMAL);
        let t = |d: [f32; 3]| {
            [
                (target[0] + d[0]).to_bits(),
                (target[1] + d[1]).to_bits(),
                (target[2] + d[2]).to_bits(),
                0,
            ]
        };
        let safe = match r.next_u32() % 4 {
            0 => [
                rn(r, 500.0).to_bits(),
                rn(r, 500.0).to_bits(),
                rn(r, 500.0).to_bits(),
                0,
            ],
            1 => t([0.1, 0.2, 0.3]),
            2 => t([0.5, 0.5, 5.0]),
            _ => t([3.0, 0.5, 0.0]),
        };
        put_vec(c, OBJ + CAM_SAFE_EYE, safe);
        let blocked = pick(r, &[0, 1]);
        let snap = pick(r, &[0, 1]);
        put32(c, OBJ + CAM_BLOCKED, blocked);
        put32(c, OBJ + CAM_SNAP, snap);
        put32(c, NASH_N, 0);
        for i in 0..4 {
            let t = pickf(r, &[-1.0, 0.0, 0.25, 0.5, 0.75, 1.0, 1.0]);
            put32(c, NASH_T + 4 * i, t);
            let z = pickf(r, &[-1.0, 1.0, 0.5, 0.0, -0.25]);
            let (nx, ny) = (rn(r, 1.0).to_bits(), rn(r, 1.0).to_bits());
            put_vec(c, NASH_NORMAL + 16 * i, [nx, ny, z, 0]);
        }
        let active = pick(r, &[0, 1, 1, 1]);
        put32(c, ANS_ACTIVE, active);
        args(c, &[OBJ]);
    }

    /// Both halves of the segment, both signs of the hit normal, no contact; with and without a
    /// script camera, a first and a repeated block, a snap, the eye close to and straight above
    /// the look-at point.
    #[test]
    fn avoid_collision_boundary() {
        run(
            a_game_camera_avoid_collision,
            0x0015_ee00,
            SEEDS * 2,
            &|c, r, _| avoid_fixture(c, r),
        );
    }

    /// At another rate the lift decays by `0.97^(60/rate)` per update (no contact, no script
    /// camera: the lift is only decayed).
    #[test]
    fn avoid_collision_decay_follows_the_rate() {
        for hz in [60u32, 120, 240] {
            let mut c = crate::difftest::fresh();
            let mut r = fakes::machine(&mut c, 7, 0xca31_0077, 0);
            avoid_fixture(&mut c, &mut r);
            for i in 0..4 {
                put32(&mut c, NASH_T + 4 * i, (-1.0f32).to_bits());
            }
            put32(&mut c, ANS_ACTIVE, 0);
            put_f(&mut c, GAME_GP - 0x6c54, 0.97);
            put_f(&mut c, OBJ + CAM_LIFT, 100.0);
            tick::set_for_test(&mut c, hz);
            a_game_camera_avoid_collision(&mut c);
            c.flush_objects();
            let got = c.bus.read32(OBJ + CAM_LIFT);
            let k = if hz == 60 {
                fc(0.97)
            } else {
                FpuF32(0.97f32.ppowf(60.0 / hz as f32).to_bits())
            };
            assert_eq!(got, (fc(100.0) * k).0, "rate {hz}");
        }
    }

    // --- The jump and landing curves. -------------------------------------------------------------

    /// The chase algorithm and its rig for the jump curves: positions, the state words and
    /// floats (ordinary and edge values), the takeoff timer around 14 and 0, the `.lit4` constants
    /// the curves load (drawn from a set that makes every comparison go both ways), the rig's
    /// answers.
    fn jump_fixture(c: &mut Cpu, r: &mut Rng) {
        const LITS: [f32; 17] = [
            0.0,
            0.25,
            0.5,
            0.97,
            1.0,
            1.5,
            2.0,
            3.0,
            4.0,
            10.0,
            -1.0,
            100.0,
            0.05,
            0.016_666_7,
            0.1,
            5.0,
            1000.0,
        ];
        arm(c);
        fill(c, r, OBJ, 0x340 / 4);
        put_vec(c, WORLD_UP, [0, 0, 0x3f80_0000, 0]);
        for off in (0x6900..=0x6aa0u32).step_by(4) {
            let v = pickf(r, &LITS);
            put32(c, GAME_GP - off, v);
        }
        let (px, py, pz) = (rn(r, 300.0), rn(r, 300.0), rn(r, 300.0));
        let (vx, vy, vz) = (rn(r, 300.0), rn(r, 300.0), rn(r, 300.0));
        put_vec(
            c,
            OBJ + CA_POS,
            [px.to_bits(), py.to_bits(), pz.to_bits(), 0],
        );
        put_vec(
            c,
            OBJ + CA_VEL,
            [vx.to_bits(), vy.to_bits(), vz.to_bits(), 0],
        );
        put32(c, OBJ + CA_RIG, RIG);
        put32(c, RIG, RVT);
        for (off, f) in [
            (0x98, 0x0015_f6a0),
            (0xa8, 0x0015_f700),
            (0x60, 0x0015_f710),
            (0xb8, 0x0015_f6e0),
        ] {
            let delta = (r.next_u32() as i16 as i32 & !3) as u32;
            c.bus.write16(RVT + off, delta as u16);
            put32(c, RVT + off + 4, f);
        }
        for off in [
            CA_JUMP_BLEND,
            CA_LAND_BLEND,
            CA_JUMP_SCALE,
            CA_AMPLITUDE,
            CA_JUMP_VEL_X,
            CA_JUMP_VEL_Y,
            CA_CURVE_T,
            CA_LAND_VEL_X,
            CA_LAND_VEL_Y,
            CA_VERTICAL_VEL,
            CA_TIME,
        ] {
            let v = rf(r);
            put32(c, OBJ + off, v);
        }
        let timer = pick(r, &[0, 1, 2, 14, 15, 14, 0xffff_ffff, 16, 5]);
        put32(c, OBJ + CA_TIMER, timer);
        let airborne = pick(r, &[0, 0, 0, 1]);
        let applying = pick(r, &[0, 1]);
        let landing = pick(r, &[0, 1]);
        let ready = pick(r, &[0, 1]);
        put32(c, OBJ + CA_AIRBORNE, airborne);
        put32(c, OBJ + CA_APPLYING, applying);
        put32(c, OBJ + CA_LANDING, landing);
        put32(c, OBJ + CA_JUMP_READY, ready);
        let set = pick(r, &[0, 1, 1, 1]);
        put32(c, INFO + INFO_SET, set);
        let landed = pick(r, &[0, 1]);
        put32(c, ANS_LANDED, landed);
        let progress = [0.0, 100.0, 299.0, 300.0, 400.0, 500.0, 501.0, 700.0];
        let (jump, land, air) = (
            pickf(r, &progress),
            pickf(r, &[0.0, 0.1, 0.3, 0.5, 1.0, 2.0, 5.0, 10.0, 100.0, 300.0]),
            pickf(r, &[0.0, 0.2, 0.5, 1.0, 2.0, 10.0, 400.0]),
        );
        put32(c, ANS_JUMP, jump);
        put32(c, ANS_LAND, land);
        put32(c, ANS_AIR, air);
        let (f12, f13, f14, f15) = (rf(r), rf(r), rf(r), rf(r));
        c.f[12] = f12;
        c.f[13] = f13;
        c.f[14] = f14;
        c.f[15] = f15;
        args(c, &[OBJ, INFO]);
    }

    /// The set-up valid and not, airborne and not, the timer at, below and above 14 and 0
    /// (rebuild, early landing by the rig, blend), the jump curves ready and not, applying and
    /// not, landing and not; the curve time at, below and above its limit; every branch of the
    /// fade and blend ramps through the random constants.
    #[test]
    fn apply_jump_curves_boundary() {
        run(
            a_chase_camera_algorithm_apply_jump_curves,
            0x0016_35f8,
            SEEDS * 3,
            &|c, r, _| jump_fixture(c, r),
        );
    }

    /// At 120 Hz the takeoff countdown (60 Hz frames) is taken down on the first tick (a new
    /// clock), not on the second and again on the third (a frame is due every second tick).
    #[test]
    fn jump_timer_counts_60_hz_frames() {
        let mut c = crate::difftest::fresh();
        let mut r = fakes::machine(&mut c, 3, 0xca31_0078, 0);
        jump_fixture(&mut c, &mut r);
        put32(&mut c, OBJ + CA_AIRBORNE, 0);
        put32(&mut c, OBJ + CA_TIMER, 5);
        put32(&mut c, INFO + INFO_SET, 1);
        put32(&mut c, ANS_LANDED, 0);
        tick::set_for_test(&mut c, 120);
        let mut seen = Vec::new();
        for _ in 0..3 {
            args(&mut c, &[OBJ, INFO]);
            a_chase_camera_algorithm_apply_jump_curves(&mut c);
            seen.push(c.bus.read32(OBJ + CA_TIMER));
        }
        assert_eq!(seen, [4, 4, 3]);
    }

    // --- List n6-camera-camera-2: the chase algorithms and the chase controller. -------------------

    /// The algorithm / controller object under test, a camera target and its owner, the owner's
    /// object at `+0x6c0` with its vtable, the algorithm's own vtable, the algorithm list, a pushed
    /// algorithm, the rig with its vtable, the rider the real quad getters read, what the gather
    /// and the rider-state fakes answer.
    const P_THIS: u32 = DATA + 0x6000;
    const P_CTL: u32 = DATA + 0x6400;
    const P_VT3: u32 = DATA + 0x6480;
    const P_LIST: u32 = DATA + 0x64c0;
    const P_ALGO: u32 = DATA + 0x6500;
    const P_RIG: u32 = DATA + 0x6540;
    const P_RVT: u32 = DATA + 0x6580;
    const P_RID2: u32 = DATA + 0x65c0;
    const P_TGT: u32 = DATA + 0x6800;
    const P_OWN: u32 = DATA + 0x6900;
    const P_VT2: u32 = DATA + 0x7300;
    const GATHER_Q: u32 = DATA + 0x7f40;
    const ANS_STATE: u32 = DATA + 0x7f60;

    macro_rules! gated_fakes_b {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    $body
                }
            )*

            /// Hook this list's fakes into the override slots (once per process) and open the
            /// gate for this machine.
            fn arm_b(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes_b! {
        fake_cam_ctor s01 OVERRIDE_0015CBA0 f_0015cba0__generated |c| answer(c, 0);
        fake_cam_dtor s01 OVERRIDE_0015CC10 f_0015cc10__generated |c| answer(c, 0);
        fake_alg_reset s02 OVERRIDE_00166C60 f_00166c60__generated |c| answer(c, 0);
        fake_alg_init s02 OVERRIDE_00166550 f_00166550__generated |c| answer(c, 0);
        fake_gather s01 OVERRIDE_00162568 f_00162568__generated |c| {
            // The gathered travel direction, written into the info the caller passes.
            let q = c.bus.read128(GATHER_Q);
            let info = c.g[A1][0] as u32;
            c.bus.write128(info + 0x20, q);
            answer(c, 0)
        };
        fake_alg_dtor s01 OVERRIDE_00162458 f_00162458__generated |c| answer(c, 0);
        fake_seg_dtor s10 OVERRIDE_0031D618 f_0031d618__generated |c| answer(c, 0);
        fake_set_immediate s01 OVERRIDE_0015D050 f_0015d050__generated |c| answer(c, 0);
        fake_chase_set s01 OVERRIDE_0015D078 f_0015d078__generated |c| answer(c, 0);
        fake_collision_flag s01 OVERRIDE_0015DAC0 f_0015dac0__generated |c| answer(c, 0);
        fake_list_push s01 OVERRIDE_0015C988 f_0015c988__generated |c| answer(c, 0);
        fake_list_clear s01 OVERRIDE_0015CB08 f_0015cb08__generated |c| answer(c, 0);
        fake_rider_state s00 OVERRIDE_0011FE98 f_0011fe98__generated |c| {
            let v = c.bus.read32(ANS_STATE);
            answer(c, v)
        };
    }

    /// Open both gates (this unit's earlier fakes and this list's).
    fn arm2(c: &mut Cpu) {
        arm(c);
        arm_b(c);
    }

    /// One of `of`, or now and then (one in four) an arbitrary word.
    fn pick_rnd(r: &mut Rng, of: &[u32]) -> u32 {
        let x = r.next_u32();
        if r.next_u32() % 4 == 0 {
            x
        } else {
            pick(r, of)
        }
    }

    /// A random word aligned to four, as the `short` delta of a vtable slot (negative too).
    fn delta(r: &mut Rng) -> u16 {
        (r.next_u32() as i16 as i32 & !3) as u16
    }

    /// The fixture of the `*_ResetForRider`s: the camera's target, its owner, the owner's object
    /// whose method 7 (the fake rig-landed test: it answers `ANS_LANDED`) is asked for the rider,
    /// the algorithm's own vtable with method 5 (the fake rig-jump), random vtable deltas.
    fn reset_fixture(c: &mut Cpu, r: &mut Rng) {
        arm2(c);
        fill(c, r, P_THIS, 0x3d0 / 4);
        put32(c, P_THIS + 0x30, P_CTL);
        put32(c, P_CTL + 4, P_OWN);
        put32(c, P_OWN + 0x6c0, P_VT2);
        let d = delta(r);
        c.bus.write16(P_VT2 + 0x38, d);
        put32(c, P_VT2 + 0x3c, 0x0015_f6a0);
        put32(c, P_THIS + 0x10, P_VT3);
        let d = delta(r);
        c.bus.write16(P_VT3 + 0x28, d);
        put32(c, P_VT3 + 0x2c, 0x0015_f700);
        let rider = pick(r, &[5, 0x1234, 0xffff_ffff, 0]);
        put32(c, ANS_LANDED, rider);
        let id = pick(r, &[rider, rider, rider.wrapping_add(1), 7]);
        args(c, &[P_THIS, id]);
        live_target(c, r, P_CTL);
    }

    /// The rider matches (the reset runs) and does not (nothing).
    #[test]
    fn matrix_reset_for_rider_boundary() {
        run(
            a_matrix_chase_camera_algorithm_reset_for_rider,
            0x0016_0ae8,
            SEEDS,
            &|c, r, _| reset_fixture(c, r),
        );
    }

    /// As above; the history flag (`+0x394`) is cleared on a match.
    #[test]
    fn relative_reset_for_rider_boundary() {
        run(
            a_relative_chase_camera_algorithm_reset_for_rider,
            0x0016_0fd0,
            SEEDS,
            &|c, r, _| reset_fixture(c, r),
        );
    }

    /// As above, without the initialisation call.
    #[test]
    fn spline_reset_for_rider_boundary() {
        run(
            a_spline_camera_algorithm_reset_for_rider,
            0x0016_1630,
            SEEDS,
            &|c, r, _| reset_fixture(c, r),
        );
    }

    /// The object is pre-filled with garbage so that every store shows (`+0x390` included).
    #[test]
    fn matrix_chase_camera_algorithm_ctor_boundary() {
        store_v0!(t, a_matrix_chase_camera_algorithm_ctor);
        run(t, 0x0016_0760, SEEDS, &|c, r, _| {
            arm2(c);
            fill(c, r, OBJ, 0x100);
            args(c, &[OBJ]);
        });
    }

    ctor_test!(
        idle_chase_camera_algorithm_ctor_boundary,
        0x0016_16a8,
        f_001616a8__generated,
        a_idle_chase_camera_algorithm_ctor
    );

    /// The tuning argument in `f12` (ordinary and edge values) is stored at `+0x390`.
    #[test]
    fn relative_chase_camera_algorithm_ctor_boundary() {
        store_v0!(t, a_relative_chase_camera_algorithm_ctor);
        run(t, 0x0016_0b70, SEEDS, &|c, r, _| {
            arm2(c);
            fill(c, r, OBJ, 0x100);
            c.f[12] = rf(r);
            args(c, &[OBJ]);
        });
    }

    /// The three segment destructors and the base, with flags of either parity.
    #[test]
    fn spline_camera_algorithm_dtor_boundary() {
        run(
            a_spline_camera_algorithm_dtor,
            0x0016_1370,
            SEEDS,
            &|c, r, _| {
                arm2(c);
                fill(c, r, P_THIS, 0x3d0 / 4);
                let flags = pick(r, &[0, 1, 2, 3, 0x1_0000, 0xffff_ffff]);
                args(c, &[P_THIS, flags]);
            },
        );
    }

    /// The default direction fixture: the gathered travel direction (long enough, short in one
    /// component, short in both: the rig's forward vector, then the world side vector), the
    /// rig's vtable (the real quad getters `GetForward` and `GetOrientation` with random deltas,
    /// the rider behind `rig + delta` at `+4`), the world vectors, the constants (the direction
    /// threshold drawn from usual and unusual values), the history flag, the angle.
    fn update_fixture(c: &mut Cpu, r: &mut Rng) {
        const LITS: [f32; 12] = [
            0.0, 0.25, 0.5, 0.64, 0.36, 1.0, 0.97, 0.03, 385.9184, 53.241573, -1.0, 100.0,
        ];
        const DIRS: [f32; 8] = [0.0, 0.0005, -0.0005, 0.001, 0.5, -2.0, 100.0, -0.25];
        arm2(c);
        fill(c, r, P_THIS, 0x3d0 / 4);
        put32(c, P_THIS + CA_RIG, P_RIG);
        put32(c, P_RIG, P_RVT);
        for k in 0..4 {
            put32(c, P_RIG + 4 + 8 * k, P_RID2);
        }
        for (off, f) in [(0x20, 0x0015_f5f8), (8, 0x0015_f598)] {
            let d = 8 * (r.next_u32() % 4) as u16;
            c.bus.write16(P_RVT + off, d);
            put32(c, P_RVT + off + 4, f);
        }
        let q = [pickf(r, &DIRS), pickf(r, &DIRS), rf(r), rf(r)];
        put_vec(c, GATHER_Q, q);
        let q = [pickf(r, &DIRS), pickf(r, &DIRS), rf(r), rf(r)];
        put_vec(c, P_RID2 + 0x1b0, q);
        rq(c, r, P_RID2 + 0x120);
        if r.next_u32() % 2 == 0 {
            put_vec(c, WORLD_UP, [0, 0, 0x3f80_0000, 0]);
        } else {
            rq(c, r, WORLD_UP);
        }
        rq(c, r, WORLD_SIDE);
        for off in (0x6b74..=0x6bacu32).step_by(4) {
            let v = pickf(r, &LITS);
            put32(c, GAME_GP - off, v);
        }
        let threshold = pickf(r, &[0.001, 0.001, 0.001, 0.5, 0.0]);
        put32(c, GAME_GP - 0x6b8c, threshold);
        let angle = rf(r);
        put32(c, P_THIS + RC_ORBIT_ANGLE, angle);
        let initialized = pick(r, &[0, 1, 1]);
        put32(c, P_THIS + RC_INITIALIZED, initialized);
        rq(c, r, P_THIS + RC_PREV_EYE_OFFSET);
        rq(c, r, P_THIS + RC_PREV_FOCUS);
        args(c, &[P_THIS]);
    }

    /// The gathered direction long enough in x, in y only, and short in both (the rig's forward
    /// vector: long enough, short in one component, short in both: the world side vector); the
    /// first update (history 0: both blends skipped) and later ones; usual and arbitrary
    /// constants, angles and quads.
    #[test]
    fn relative_update_boundary() {
        run(
            a_relative_chase_camera_algorithm_update,
            0x0016_0bf8,
            SEEDS * 3,
            &|c, r, _| update_fixture(c, r),
        );
    }

    /// The controller table of default algorithms (`gp + 0x1ce0`), random.
    fn algorithm_table(c: &mut Cpu, r: &mut Rng) {
        for i in 0..8 {
            let v = r.next_u32();
            put32(c, GAME_GP + 0x1ce0 + 4 * i, v);
        }
    }

    /// Indices 0 to 3 and 7; the flags (random) lose bits 0 to 2.
    #[test]
    fn chase_cam_controller_init_state_boundary() {
        run(
            a_chase_cam_controller_init_state,
            0x0016_1950,
            SEEDS,
            &|c, r, _| {
                arm2(c);
                fill(c, r, P_THIS, 0x50 / 4);
                algorithm_table(c, r);
                let index = pick(r, &[0, 1, 2, 3, 7]);
                args(c, &[P_THIS, index]);
            },
        );
    }

    /// The base constructor (faked) with `a2`, the stores, then `InitState` (the real one) with
    /// `a1` as the index.
    #[test]
    fn chase_cam_controller_ctor_boundary() {
        store_v0!(t, a_chase_cam_controller_ctor);
        run(t, 0x0016_19a8, SEEDS, &|c, r, _| {
            arm2(c);
            fill(c, r, P_THIS, 0x50 / 4);
            algorithm_table(c, r);
            let index = pick(r, &[0, 1, 2, 3, 7]);
            let a2 = r.next_u32();
            args(c, &[P_THIS, index, a2]);
        });
    }

    /// An object present or absent (the delete is called either way), flags of either parity.
    #[test]
    fn chase_cam_controller_dtor_boundary() {
        run(
            a_chase_cam_controller_dtor,
            0x0016_1a10,
            SEEDS,
            &|c, r, _| {
                arm2(c);
                fill(c, r, P_THIS, 0x50 / 4);
                let object = pick_rnd(r, &[0]);
                put32(c, P_THIS + CC_TARGET, object);
                let flags = pick(r, &[0, 1, 2, 3, 0xffff_ffff]);
                args(c, &[P_THIS, flags]);
            },
        );
    }

    /// A previous object (deleted) and none; the new one random or null.
    #[test]
    fn chase_cam_controller_set_target_boundary() {
        run(
            a_chase_cam_controller_set_target,
            0x0016_1a60,
            SEEDS,
            &|c, r, _| {
                arm2(c);
                fill(c, r, P_THIS, 0x50 / 4);
                let old = pick_rnd(r, &[0]);
                put32(c, P_THIS + CC_TARGET, old);
                let new = pick_rnd(r, &[0]);
                args(c, &[P_THIS, new]);
            },
        );
    }

    /// An empty list (push with 1.0) and a non-empty one with a weight of exactly 1.0 (clear
    /// first), another weight, zero and arbitrary bits (no clear); the pushed algorithm's blend
    /// word is copied to `+0x18`.
    #[test]
    fn chase_cam_controller_push_algorithm_boundary() {
        run(
            a_chase_cam_controller_push_algorithm,
            0x0016_1e58,
            SEEDS,
            &|c, r, _| {
                arm2(c);
                fill(c, r, P_THIS, 0x50 / 4);
                fill(c, r, P_ALGO, 0x10 / 4);
                put32(c, P_THIS + CC_LIST, P_LIST);
                let count = pick_rnd(r, &[0, 1]);
                put32(c, P_LIST + 4, count);
                c.f[12] = pickf(r, &[1.0, 1.0, 0.5, 0.0, -1.0]);
                if r.next_u32() % 5 == 0 {
                    c.f[12] = rf(r);
                }
                args(c, &[P_THIS, P_ALGO]);
            },
        );
    }

    /// Flags with and without bits 0 to 2 (the immediate switch runs only without); the owner's
    /// index 0 to 3 picks the table slot that is written.
    #[test]
    fn chase_cam_controller_set_default_algorithm_boundary() {
        run(
            a_chase_cam_controller_set_default_algorithm,
            0x0016_1ef0,
            SEEDS,
            &|c, r, _| {
                arm2(c);
                fill(c, r, P_THIS, 0x50 / 4);
                algorithm_table(c, r);
                put32(c, P_THIS + CC_TARGET, P_TGT);
                let rider = DATA + 0x2_0000;
                put32(c, P_TGT + 4, rider);
                let index = pick(r, &[0, 1, 2, 3]);
                put32(c, rider + 0x870, index);
                hold_live::<Rider>(c, rider);
                live_target(c, r, P_TGT);
                let flags = pick_rnd(r, &[0, 0, 1, 2, 4, 8, 0x10]);
                put32(c, P_THIS + CC_FLAGS, flags);
                let algorithm = r.next_u32();
                args(c, &[P_THIS, algorithm]);
            },
        );
    }

    /// States 0x4c, 0x5d (with the replay flag, with spoke mode, with neither) and others; every
    /// flag combination of bits 0 to 2.
    #[test]
    fn chase_cam_controller_begin_script_camera_boundary() {
        run(
            a_chase_cam_controller_begin_script_camera,
            0x0016_1fa0,
            SEEDS,
            &|c, r, _| {
                arm2(c);
                fill(c, r, P_THIS, 0x50 / 4);
                let flags = pick_rnd(r, &[0, 1, 2, 3, 4, 5, 6, 7, 8]);
                put32(c, P_THIS + CC_FLAGS, flags);
                let state = pick_rnd(r, &[0x4c, 0x5d, 0x5d, 0x5d, 0x42, 0]);
                args(c, &[P_THIS, state]);
            },
        );
    }

    /// The mode 0x5d (the default algorithm is taken instead) and others; the flags lose bit 0.
    #[test]
    fn chase_cam_controller_clear_override_boundary() {
        run(
            a_chase_cam_controller_clear_override,
            0x0016_20d0,
            SEEDS,
            &|c, r, _| {
                arm2(c);
                fill(c, r, P_THIS, 0x50 / 4);
                let mode = pick_rnd(r, &[0x5d, 0x5d, 0x42]);
                put32(c, P_THIS + CC_MODE, mode);
                c.f[12] = rf(r);
                args(c, &[P_THIS]);
            },
        );
    }

    /// The state reset (faked) and the immediate switch to the default algorithm.
    #[test]
    fn chase_cam_reset_to_default_boundary() {
        run(
            a_chase_cam_reset_to_default,
            0x0016_2170,
            SEEDS,
            &|c, r, _| {
                arm2(c);
                fill(c, r, P_THIS, 0x50 / 4);
                args(c, &[P_THIS]);
            },
        );
    }

    /// Flags with a mode bit already set (no blend) and without (the blend, with the rider's main
    /// state 5 or not); the steps are drawn from usual and unusual constants.
    #[test]
    fn chase_cam_controller_enter_spoke_mode_boundary() {
        run(
            a_chase_cam_controller_enter_spoke_mode,
            0x0016_21a8,
            SEEDS,
            &|c, r, _| {
                arm2(c);
                fill(c, r, P_THIS, 0x50 / 4);
                let flags = pick_rnd(r, &[0, 0, 1, 2, 3, 4, 5, 8]);
                put32(c, P_THIS + CC_FLAGS, flags);
                put32(c, P_THIS + CC_TARGET, P_TGT);
                put32(c, P_TGT + 4, P_OWN);
                live_target(c, r, P_TGT);
                let state = pick(r, &[5, 5, 4, 0]);
                put32(c, ANS_STATE, state);
                for off in [0x6b20, 0x6b1c, 0x6b18] {
                    let v = pickf(r, &[0.0, 0.6, 1.2, 1.0, 0.0166667, 2.0, -1.0]);
                    put32(c, GAME_GP - off, v);
                }
                args(c, &[P_THIS]);
            },
        );
    }

    /// A mode bit set (nothing but the flag cleared) and neither (the blend back, with the step
    /// 1.0 left alone and others).
    #[test]
    fn chase_cam_controller_exit_spoke_mode_boundary() {
        run(
            a_chase_cam_controller_exit_spoke_mode,
            0x0016_2218,
            SEEDS,
            &|c, r, _| {
                arm2(c);
                fill(c, r, P_THIS, 0x50 / 4);
                let flags = pick_rnd(r, &[0, 0, 1, 2, 3, 4, 5, 8]);
                put32(c, P_THIS + CC_FLAGS, flags);
                let step = pickf(r, &[1.0 / 150.0, 1.0, 0.0, 0.5]);
                put32(c, GAME_GP - 0x6b14, step);
                args(c, &[P_THIS]);
            },
        );
    }

    /// Replay flag set (nothing) and not (the blend to 0x44).
    #[test]
    fn chase_cam_start_post_race_camera_boundary() {
        run(
            a_chase_cam_start_post_race_camera,
            0x0016_2258,
            SEEDS,
            &|c, r, _| {
                arm2(c);
                fill(c, r, P_THIS, 0x50 / 4);
                let flags = pick_rnd(r, &[0, 1, 2, 3]);
                put32(c, P_THIS + CC_FLAGS, flags);
                let step = pickf(r, &[1.0 / 60.0, 1.0, 0.0, 0.5]);
                put32(c, GAME_GP - 0x6b10, step);
                args(c, &[P_THIS]);
            },
        );
    }

    /// The two blend steps (`f12` of the switch) follow the game's rate: `raw * 60 / rate`,
    /// unchanged at 60 and for the instant 1.0.
    #[test]
    fn spoke_and_post_race_blend_steps_follow_the_rate() {
        for hz in [60u32, 120, 240] {
            for (adapter, lit_off) in [
                (
                    a_chase_cam_controller_exit_spoke_mode as fn(&mut Cpu),
                    0x6b14u32,
                ),
                (a_chase_cam_start_post_race_camera as fn(&mut Cpu), 0x6b10),
            ] {
                for raw in [1.0f32 / 150.0, 1.0 / 60.0, 1.0] {
                    let mut c = crate::difftest::fresh();
                    let _ = fakes::machine(&mut c, 9, 0xca31_0079, 0);
                    arm2(&mut c);
                    put32(&mut c, P_THIS + CC_FLAGS, 0);
                    put_f(&mut c, GAME_GP - lit_off, raw);
                    tick::set_for_test(&mut c, hz);
                    args(&mut c, &[P_THIS]);
                    adapter(&mut c);
                    let want = if hz == 60 || raw == 1.0 {
                        raw.to_bits()
                    } else {
                        (fc(raw) * fc(60.0 / hz as f32)).0
                    };
                    assert_eq!(c.f[12], want, "rate {hz}, step {raw}");
                }
            }
        }
    }

    // --- List n6-camera-camera-3. ------------------------------------------------------------------

    macro_rules! gated_fakes_c {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    $body
                }
            )*

            /// Hook list 3's fakes into the override slots (once per process) and open the
            /// gate for this machine.
            fn arm_c(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    /// The object under test, the rig object with its vtable, the quad the rig's method writes
    /// and the quads the first and the second `RotateByPitch` answer.
    const S3_THIS: u32 = DATA + 0x8000;
    const S3_RIG: u32 = DATA + 0x8400;
    const S3_VT: u32 = DATA + 0x8500;
    const S3_RIGQ: u32 = DATA + 0x8600;
    const S3_ROT_N: u32 = DATA + 0x8640;
    const S3_ROT_Q: u32 = DATA + 0x8650;
    const S3_OUT: u32 = DATA + 0x8700;

    gated_fakes_c! {
        fake_rotate s02 OVERRIDE_001668B8 f_001668b8__generated |c| {
            // The first call turns the direction it is given (a1) in place; the second one
            // answers a fixed quad (its input is stack the old body never wrote).
            let n = c.bus.read32(S3_ROT_N);
            c.bus.write32(S3_ROT_N, n + 1);
            let io = c.g[A1][0] as u32;
            if n == 0 {
                let q = c.bus.read128(io);
                let mut out = 0u128;
                for i in 0..4 {
                    let lane = FpuF32((q >> (32 * i)) as u32);
                    out |= ((lane * fc(0.5) + fc(0.25)).0 as u128) << (32 * i);
                }
                c.bus.write128(io, out);
            } else {
                let q = c.bus.read128(S3_ROT_Q + 16 * (n & 1));
                c.bus.write128(io, q);
            }
            answer(c, 0)
        };
        fake_asin s10 OVERRIDE_0031C128 f_0031c128__generated |c| {
            let x = FpuF32(c.f[12]);
            answer_f(c, (x * fc(0.375) + fc(0.125)).0)
        };
        fake_rig_out s01 OVERRIDE_0015F690 f_0015f690__generated |c| {
            let q = c.bus.read128(S3_RIGQ);
            let out = c.g[A0][0] as u32;
            c.bus.write128(out, q);
            answer(c, 0)
        };
    }

    /// Both earlier gates and this list's.
    fn arm3(c: &mut Cpu) {
        arm2(c);
        arm_c(c);
    }

    macro_rules! ctor3_test {
        ($test:ident, $addr:expr, $gen:ident, $adapter:ident) => {
            #[test]
            fn $test() {
                store_v0!(t, $adapter);
                run(t, $addr, SEEDS, &|c, r, _| {
                    arm3(c);
                    fill(c, r, OBJ, 0x20);
                    args(c, &[OBJ]);
                });
            }
        };
    }

    /// The default field of view comes from the faked getter; the garbage object shows every
    /// store; the constants at `gp - 0x6b0c` are arbitrary.
    #[test]
    fn rider_camera_algorithm_ctor_boundary() {
        store_v0!(t, a_rider_camera_algorithm_ctor);
        run(t, 0x0016_22b0, SEEDS, &|c, r, _| {
            arm3(c);
            fill(c, r, OBJ, 0x20);
            let (fov, third) = (rf(r), rf(r));
            put32(c, ANS_FOV, fov);
            put32(c, GAME_GP - 0x6b0c, third);
            args(c, &[OBJ]);
        });
    }

    ctor3_test!(
        lazy_chase_camera_algorithm_ctor_boundary,
        0x0016_82b8,
        f_001682b8__generated,
        a_lazy_chase_camera_algorithm_ctor
    );
    ctor3_test!(
        look_back_chase_camera_algorithm_ctor_boundary,
        0x0016_8650,
        f_00168650__generated,
        a_look_back_chase_camera_algorithm_ctor
    );
    ctor3_test!(
        mid_right_chase_camera_algorithm_ctor_boundary,
        0x0016_89c8,
        f_001689c8__generated,
        a_mid_right_chase_camera_algorithm_ctor
    );
    ctor3_test!(
        mid_left_chase_camera_algorithm_ctor_boundary,
        0x0016_8cd8,
        f_00168cd8__generated,
        a_mid_left_chase_camera_algorithm_ctor
    );

    /// Twelve draws from the faked `Rand_NextMain` (a script of eight words, repeated), random
    /// amplitudes (ordinary, zero, negative and edge values) and `gp - 0x68d4`; the object is
    /// garbage so that every store and every cleared word shows.
    #[test]
    fn chase_camera_start_shake_boundary() {
        run(
            a_chase_camera_start_shake,
            0x0016_56b0,
            SEEDS,
            &|c, r, _| {
                arm3(c);
                fill(c, r, OBJ, 0x300 / 4);
                put32(c, RAND_N, 0);
                for i in 0..8 {
                    let v = r.next_u32();
                    put32(c, RAND_SCRIPT + 4 * i, v);
                }
                for i in 0..3 {
                    c.f[12 + i] = rf(r);
                }
                let k = rf(r);
                put32(c, GAME_GP - 0x68d4, k);
                args(c, &[OBJ]);
            },
        );
    }

    /// The fixture of `SmoothPitch`: the camera (pitch, smoothed pitch, focus and eye), the rig
    /// object with its method 1 (`fake_rig_out`), the three constants, the four floats and the
    /// answers of the two aims. The smoothed pitch below the pitch and above; lengths below and
    /// above the floor (the angle is 0 or `pi/2 - asin(..)`); the target angle small and large
    /// (the share limited or not); the rate is 60 (the old body has no rate conversion; see the rate test).
    fn smooth_pitch_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        arm3(c);
        fill(c, r, S3_THIS, 0x300 / 4);
        let (pitch, smoothed) = (rf(r), rf(r));
        put32(c, S3_THIS + 0x54, pitch);
        put32(c, S3_THIS + 0x1d8, smoothed);
        rq(c, r, S3_THIS + 0x20);
        rq(c, r, S3_THIS + 0x40);
        put32(c, S3_THIS + 0x30, S3_RIG);
        put32(c, S3_RIG, S3_VT);
        let d = delta(r);
        c.bus.write16(S3_VT + 8, d);
        put32(c, S3_VT + 0xc, 0x0015_f690);
        rq(c, r, S3_RIGQ);
        rq(c, r, S3_ROT_Q);
        rq(c, r, S3_ROT_Q + 16);
        put32(c, S3_ROT_N, 0);
        let floor = pickf(r, &[0.0, 0.001, 1.0, 1.0e6, 1.0e30]);
        put32(c, GAME_GP - 0x68c0, floor);
        put32(c, GAME_GP - 0x68bc, 1.5707964f32.to_bits());
        put32(c, GAME_GP - 0x68b8, 0.017453292f32.to_bits());
        for i in 0..4 {
            c.f[12 + i] = if i < 2 {
                pickf(r, &[0.0, 10.0, 90.0, 1000.0, -5.0])
            } else {
                pickf(r, &[0.0, 0.25, 0.5, 0.9, 1.0, 1.5])
            };
            if r.next_u32() % 8 == 0 {
                c.f[12 + i] = rf(r);
            }
        }
        let _ = seed;
        args(c, &[S3_THIS]);
    }

    #[test]
    fn chase_camera_algorithm_smooth_pitch_boundary() {
        run(
            a_chase_camera_algorithm_smooth_pitch,
            0x0016_62a0,
            SEEDS * 3,
            &|c, r, seed| smooth_pitch_fixture(c, r, seed),
        );
    }

    macro_rules! getter3_test {
        ($test:ident, $addr:expr, $gen:ident, $adapter:ident, $off:expr) => {
            #[test]
            fn $test() {
                store_f0!(t, $adapter);
                run(t, $addr, SEEDS, &|c, r, _| {
                    let v = rf(r);
                    put32(c, GAME_GP - $off, v);
                });
            }
        };
    }

    getter3_test!(
        default_heading_p_boundary,
        0x0016_7d88,
        f_00167d88__generated,
        a_chase_camera_algorithm_default_heading_p,
        0x6788
    );
    getter3_test!(
        default_heading_i_boundary,
        0x0016_7d98,
        f_00167d98__generated,
        a_chase_camera_algorithm_default_heading_i,
        0x6784
    );
    getter3_test!(
        default_heading_d_boundary,
        0x0016_7da8,
        f_00167da8__generated,
        a_chase_camera_algorithm_default_heading_d,
        0x6780
    );
    getter3_test!(
        camera_algorithm_default_fov_boundary,
        0x0016_7e30,
        f_00167e30__generated,
        a_camera_algorithm_default_fov,
        0x677c
    );
    getter3_test!(
        mid_right_get_eye_drop_boundary,
        0x0016_8a30,
        f_00168a30__generated,
        a_mid_right_chase_camera_algorithm_get_eye_drop,
        0x66d0
    );
    getter3_test!(
        mid_left_get_eye_drop_boundary,
        0x0016_8d40,
        f_00168d40__generated,
        a_mid_left_chase_camera_algorithm_get_eye_drop,
        0x660c
    );

    /// The ring (garbage beforehand) takes `f12` (zero and others) in its two sample rings and
    /// zero in the third, and the cursor is cleared.
    #[test]
    fn clear_heading_ring_boundary() {
        run(
            a_chase_camera_algorithm_clear_heading_ring,
            0x0016_7db8,
            SEEDS,
            &|c, r, _| {
                fill(c, r, OBJ, 0x50 / 4);
                c.f[12] = pickf(r, &[0.0, 0.0, 1.0, -2.5]);
                if r.next_u32() % 4 == 0 {
                    c.f[12] = rf(r);
                }
                args(c, &[OBJ]);
            },
        );
    }

    /// The returned `out` and the copied quad (the vector at `0x4ff120` random).
    #[test]
    fn camera_algorithm_get_look_at_boundary() {
        store_v0!(t, a_camera_algorithm_get_look_at);
        run(t, 0x0016_7e40, SEEDS, &|c, r, _| {
            rq(c, r, DEFAULT_LOOK_AT);
            fill(c, r, S3_OUT, 8);
            args(c, &[S3_OUT]);
        });
    }

    #[test]
    fn rider_camera_algorithm_get_look_at_boundary() {
        store_v0!(t, a_rider_camera_algorithm_get_look_at);
        run(t, 0x0016_7fa0, SEEDS, &|c, r, _| {
            rq(c, r, OBJ + 0x20);
            fill(c, r, S3_OUT, 8);
            args(c, &[S3_OUT, OBJ]);
        });
    }

    /// Method 5 of the algorithm's vtable (the faked rig-jump) with a random, aligned delta
    /// (negative too): the call's `this` is `algorithm + delta`.
    #[test]
    fn camera_algorithm_tick_boundary() {
        run(a_camera_algorithm_tick, 0x0016_7e68, SEEDS, &|c, r, _| {
            arm3(c);
            fill(c, r, S3_THIS, 0x20 / 4);
            put32(c, S3_THIS + 0x10, S3_VT);
            let d = delta(r);
            c.bus.write16(S3_VT + 0x28, d);
            put32(c, S3_VT + 0x2c, 0x0015_f700);
            args(c, &[S3_THIS]);
        });
    }

    /// The rider matches (the reset, the initialisation with `f12 = gp - off` / `f13 = 300.0`
    /// and the notification run) and does not (nothing).
    #[test]
    fn look_back_reset_for_rider_boundary() {
        run(
            a_look_back_chase_camera_algorithm_reset_for_rider,
            0x0016_8940,
            SEEDS,
            &|c, r, _| {
                reset_fixture(c, r);
                arm3(c);
                let v = rf(r);
                put32(c, GAME_GP - 0x66d4, v);
            },
        );
    }

    #[test]
    fn mid_right_reset_for_rider_boundary() {
        run(
            a_mid_right_chase_camera_algorithm_reset_for_rider,
            0x0016_8c50,
            SEEDS,
            &|c, r, _| {
                reset_fixture(c, r);
                arm3(c);
                let v = rf(r);
                put32(c, GAME_GP - 0x6610, v);
            },
        );
    }

    /// The four constants land in their slots, the flag word is 1.
    #[test]
    fn mid_right_get_tuning_boundary() {
        run(
            a_mid_right_chase_camera_algorithm_get_tuning,
            0x0016_8a40,
            SEEDS,
            &|c, r, _| {
                fill(c, r, S3_OUT, 8);
                for off in [0x66cc, 0x66c8, 0x66c4, 0x66c0] {
                    let v = rf(r);
                    put32(c, GAME_GP - off, v);
                }
                args(c, &[OBJ, S3_OUT]);
            },
        );
    }
    // --- List n6-camera-camera-4. ------------------------------------------------------------------

    macro_rules! gated_fakes_d {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    $body
                }
            )*

            /// Hook list 4's fakes into the override slots (once per process) and open the
            /// gate for this machine.
            fn arm_d(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    /// The object under test, the info / output quads, the rig and its vtable, the algorithm
    /// vtable, the rider-side object behind the rig, the allocator's pool and counter, the rig
    /// fake's counter and quads, what the streamer and world painter fakes answer, the world
    /// cache and its holder, the controllers, list, nodes and algorithms of the view.
    const K_THIS: u32 = DATA + 0x9000;
    const K_INFO: u32 = DATA + 0x9600;
    const K_POS: u32 = DATA + 0x9680;
    const K_LOOK: u32 = DATA + 0x96a0;
    const K_BIN: u32 = DATA + 0x96c0;
    const K_RIG: u32 = DATA + 0x9700;
    const K_RVT: u32 = DATA + 0x9710;
    const K_AVT: u32 = DATA + 0x9780;
    const K_LIST: u32 = DATA + 0x9b00;
    const K_NODE: u32 = DATA + 0x9b40;
    const K_CTLA: u32 = DATA + 0x9e00;
    const K_CTLB: u32 = DATA + 0x9e20;
    const K_ALG: u32 = DATA + 0xa000;
    const K_POOL: u32 = DATA + 0xa800;
    const K_CACHE: u32 = DATA + 0xb000;
    const K_OWN: u32 = DATA + 0xc000;
    const K_ALLOC_N: u32 = DATA + 0x7d00;
    const K_RIGQ_N: u32 = DATA + 0x7d10;
    const K_RIGQ: u32 = DATA + 0x7d20;
    const K_ANS_FOUND: u32 = DATA + 0x7d80;
    const K_ANS_CLEAR: u32 = DATA + 0x7d84;
    const K_ANS_CAM: u32 = DATA + 0x7d88;
    /// Nonzero: the old side's `Streamer_SetView` runs real (folded), as the typed side sets the
    /// view slot natively.
    const K_REAL_SET_VIEW: u32 = DATA + 0x7d8c;
    const SNAP_MUTATE_INPUTS: u32 = DATA + 0x3f06c;
    const SNAP_MUTATION_MAGIC: u32 = 0x6e12_0010;
    const K_HOLDER: u32 = DATA + 0x7d90;

    /// The four lanes of the quad at `a` as FPU floats, and back.
    fn k4_lanes(c: &mut Cpu, a: u32) -> [FpuF32; 4] {
        let q = c.bus.read128(a);
        [
            FpuF32(q as u32),
            FpuF32((q >> 32) as u32),
            FpuF32((q >> 64) as u32),
            FpuF32((q >> 96) as u32),
        ]
    }

    fn k4_put_lanes(c: &mut Cpu, a: u32, v: [FpuF32; 4]) {
        let q = (v[0].0 as u128)
            | (v[1].0 as u128) << 32
            | (v[2].0 as u128) << 64
            | (v[3].0 as u128) << 96;
        c.bus.write128(a, q);
    }

    gated_fakes_d! {
        fake_d_input_map s10 OVERRIDE_00320FA8 f_00320fa8__generated |c| {
            let m = (c.g[A0][0] as u32).wrapping_mul(7)
                ^ (c.g[A1][0] as u32).wrapping_mul(13)
                ^ (c.g[A2][0] as u32).wrapping_mul(29)
                ^ c.f[12];
            answer_f(c, m)
        };
        fake_d_base_ctor s01 OVERRIDE_0015D698 f_0015d698__generated |c| {
            let a0 = c.g[A0][0] as u32;
            answer(c, a0)
        };
        fake_d_default3_ctor s02 OVERRIDE_00176D68 f_00176d68__generated |c| {
            if c.bus.read32(SNAP_MUTATE_INPUTS) == SNAP_MUTATION_MAGIC {
                put_vec(c, K_POS, [10.0f32.to_bits(), (-5.0f32).to_bits(), 20.0f32.to_bits(), 0]);
                put_vec(c, K_LOOK, [1.0f32.to_bits(), 4.0f32.to_bits(), (-3.0f32).to_bits(), 0]);
            }
            answer(c, 0)
        };
        fake_d_alloc s10 OVERRIDE_00317D70 f_00317d70__generated |c| {
            let n = c.bus.read32(K_ALLOC_N);
            c.bus.write32(K_ALLOC_N, n + 1);
            answer(c, K_POOL + 0x100 * (n % 8))
        };
        fake_d_manual_ctor s01 OVERRIDE_0015CD80 f_0015cd80__generated |c| {
            let a0 = c.g[A0][0] as u32;
            answer(c, a0)
        };
        fake_d_chase_ctor s01 OVERRIDE_001619A8 f_001619a8__generated |c| {
            let a0 = c.g[A0][0] as u32;
            answer(c, a0)
        };
        fake_d_script_ctor s02 OVERRIDE_00168FE8 f_00168fe8__generated |c| {
            let a0 = c.g[A0][0] as u32;
            answer(c, a0)
        };
        fake_d_set_override s01 OVERRIDE_00162060 f_00162060__generated |c| answer(c, 0);
        fake_d_reset_default s01 OVERRIDE_0015E030 f_0015e030__generated |c| answer(c, 0);
        fake_d_streamer_set s13 OVERRIDE_003A9658 f_003a9658__generated |c| {
            if c.bus.read32(K_REAL_SET_VIEW) != 0 {
                fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body)
            } else {
                answer(c, 0)
            }
        };
        fake_d_streamer_clear s13 OVERRIDE_003A96E0 f_003a96e0__generated |c| {
            let out = c.g[A3][0] as u32;
            let v = c.bus.read32(K_ANS_CLEAR);
            c.bus.write32(out, v);
            let found = c.bus.read32(K_ANS_FOUND);
            answer(c, found)
        };
        fake_d_avoid s01 OVERRIDE_0015EE00 f_0015ee00__generated |c| answer(c, 0);
        fake_d_update_shake s01 OVERRIDE_0015E460 f_0015e460__generated |c| answer(c, 0);
        fake_d_angles s02 OVERRIDE_00166640 f_00166640__generated |c| answer(c, 0);
        fake_d_build s02 OVERRIDE_00166F90 f_00166f90__generated |c| {
            // The output view from the algorithm's two quads (`+0x20`, `+0x40`).
            let a0 = c.g[A0][0] as u32;
            let p = k4_lanes(c, a0 + 0x20);
            let l = k4_lanes(c, a0 + 0x40);
            let (half, quarter) = (fc(0.5), fc(0.25));
            k4_put_lanes(c, a0 + 0x60, p.map(|v| v * half + quarter));
            k4_put_lanes(c, a0 + 0x70, l.map(|v| v * quarter + half));
            answer(c, 0)
        };
        fake_d_wp_update s09 OVERRIDE_002ED490 f_002ed490__generated |c| answer(c, 0);
        fake_d_wp_camera s09 OVERRIDE_002EE3B8 f_002ee3b8__generated |c| {
            let v = c.bus.read32(K_ANS_CAM);
            answer_f(c, v)
        };
        fake_d_sincos s10 OVERRIDE_0031BE50 f_0031be50__generated |c| {
            let x = FpuF32(c.f[12]);
            let sin = x * fc(0.5) + fc(0.125);
            let cos = x * fc(0.25) + fc(0.5);
            let (p, q) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
            c.bus.write32(p, sin.0);
            c.bus.write32(q, cos.0);
            answer(c, 0)
        };
        fake_d_pos_quat s10 OVERRIDE_0031B748 f_0031b748__generated |c| {
            // The position is the matrix's fourth row, the "quaternion" a mix of the first
            // three: every row of the matrix shows in the output.
            let (out, m) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
            let r0 = k4_lanes(c, m);
            let r1 = k4_lanes(c, m + 0x10);
            let r2 = k4_lanes(c, m + 0x20);
            let r3 = k4_lanes(c, m + 0x30);
            let mut q = [FpuF32::ZERO; 4];
            for l in 0..4 {
                q[l] = r0[l] * fc(0.5) + r1[l] * fc(0.25) + r2[l] * fc(0.125);
            }
            k4_put_lanes(c, out, r3);
            k4_put_lanes(c, out + 0x10, q);
            answer(c, 0)
        };
        fake_d_rig_quad s01 OVERRIDE_0015F680 f_0015f680__generated |c| {
            // A rig method `fn(out, rig)`: the next quad of the script.
            let n = c.bus.read32(K_RIGQ_N);
            c.bus.write32(K_RIGQ_N, n + 1);
            let q = c.bus.read128(K_RIGQ + 0x10 * (n % 4));
            let out = c.g[A0][0] as u32;
            c.bus.write128(out, q);
            answer(c, 0)
        };
    }

    /// Every gate of this unit.
    fn arm4(c: &mut Cpu) {
        arm3(c);
        arm_d(c);
    }

    /// A float's bits: mostly small ordinary values, now and then an edge value.
    fn k4_f(r: &mut Rng) -> u32 {
        if r.next_u32() % 4 == 0 {
            rf(r)
        } else {
            rn(r, 3.0).to_bits()
        }
    }

    fn k4_q(c: &mut Cpu, r: &mut Rng, a: u32) {
        let v = [k4_f(r), k4_f(r), k4_f(r), k4_f(r)];
        put_vec(c, a, v);
    }

    /// The script of the rig fake: four random quads (small, large, ordinary).
    fn k4_rig_script(c: &mut Cpu, r: &mut Rng) {
        put32(c, K_RIGQ_N, 0);
        for i in 0..4 {
            match r.next_u32() % 3 {
                0 => put_vec(
                    c,
                    K_RIGQ + 0x10 * i,
                    [
                        pickf(r, &[0.1, 0.2]),
                        pickf(r, &[0.1, 0.0]),
                        pickf(r, &[0.2, 0.1]),
                        0,
                    ],
                ),
                1 => put_vec(
                    c,
                    K_RIGQ + 0x10 * i,
                    [
                        pickf(r, &[3.0, -2.0]),
                        pickf(r, &[1.0, 0.0]),
                        pickf(r, &[0.5, -4.0]),
                        0,
                    ],
                ),
                _ => k4_q(c, r, K_RIGQ + 0x10 * i),
            }
        }
    }

    // --- The small ones. ----------------------------------------------------------------------------

    /// The map and code of the binding, the value (`a1`, `f12`) all reach the map's evaluation;
    /// its float comes back.
    #[test]
    fn input_binding_eval_float_boundary() {
        store_f0!(t, a_input_binding_eval_float);
        run(t, 0x0032_0bf0, SEEDS, &|c, r, seed| {
            arm4(c);
            let (code, map) = (r.next_u32(), r.next_u32());
            if seed % 2 == 1 {
                // A live typed input: its words in RAM are stale, the object holds the values.
                put32(c, K_BIN, !code);
                put32(c, K_BIN + 4, !map);
                let i = c.object::<ssx3_game_base::input::Input>(K_BIN);
                i.pad = code;
                i.map = map;
            } else {
                put32(c, K_BIN, code);
                put32(c, K_BIN + 4, map);
            }
            c.f[12] = rf(r);
            let v = r.next_u32();
            args(c, &[K_BIN, v]);
        });
    }

    /// The four constants land in their slots, the flag word is 1.
    #[test]
    fn mid_left_get_tuning_boundary() {
        run(
            a_mid_left_chase_camera_algorithm_get_tuning,
            0x0016_8d50,
            SEEDS,
            &|c, r, _| {
                fill(c, r, S3_OUT, 8);
                for off in [0x6608, 0x6604, 0x6600, 0x65fc] {
                    let v = rf(r);
                    put32(c, GAME_GP - off, v);
                }
                args(c, &[OBJ, S3_OUT]);
            },
        );
    }

    /// The rider matches (the reset, the initialisation with `f12 = gp - 0x654c` / `f13 = 300.0`
    /// and the notification run) and does not (nothing).
    #[test]
    fn mid_left_reset_for_rider_boundary() {
        run(
            a_mid_left_chase_camera_reset_for_rider,
            0x0016_8f60,
            SEEDS,
            &|c, r, _| {
                reset_fixture(c, r);
                arm4(c);
                let v = rf(r);
                put32(c, GAME_GP - 0x654c, v);
            },
        );
    }

    /// The wrapper hands its argument on and returns the callee's result.
    #[test]
    fn check_distance_reset_wrapper_boundary() {
        store_v0!(t, a_chase_camera_check_distance_reset_wrapper);
        run(t, 0x0016_6530, SEEDS, &|c, r, _| {
            arm4(c);
            fill(c, r, K_THIS, 8);
            args(c, &[K_THIS]);
        });
    }

    /// The five splines' destructors, the vtables and the delete on the flag (garbage object, so
    /// every store shows).
    #[test]
    fn chase_camera_algorithm_dtor_boundary() {
        run(
            a_chase_camera_algorithm_dtor,
            0x0016_2458,
            SEEDS,
            &|c, r, _| {
                arm4(c);
                fill(c, r, K_THIS, 0x340 / 4);
                let flags = pick(r, &[0, 1, 2, 3, 0x1_0000, 0x1_0001, 0xffff_ffff]);
                args(c, &[K_THIS, flags]);
            },
        );
    }

    /// The vtable and the base destructor with the flags it was given.
    #[test]
    fn manual_chase_camera_algorithm_dtor_boundary() {
        run(
            a_manual_chase_camera_algorithm_dtor,
            0x0016_0478,
            SEEDS,
            &|c, r, _| {
                arm4(c);
                fill(c, r, K_THIS, 0x40 / 4);
                let flags = pick(r, &[0, 1, 2, 3, 0x1_0001, 0xffff_ffff]);
                args(c, &[K_THIS, flags]);
            },
        );
    }

    /// Garbage object, so the cleared words and the three stores of each constant show; the
    /// entry is the function's own.
    #[test]
    fn camera_wobble_init_boundary() {
        store_v0!(t, a_camera_wobble_init);
        run(t, 0x0015_fff0, SEEDS, &|c, r, _| {
            fill(c, r, K_THIS, 0x40 / 4);
            let (a, b) = (rf(r), rf(r));
            put32(c, GAME_GP - 0x6c2c, a);
            put32(c, GAME_GP - 0x6c28, b);
            args(c, &[K_THIS]);
        });
    }

    /// The amount zero (everything cleared) and not; the timer below and above the period (the
    /// timer grows, or the two draws renew the targets); random draws.
    #[test]
    fn camera_wobble_update_target_boundary() {
        run(
            a_camera_wobble_update_target,
            0x0016_0028,
            SEEDS,
            &|c, r, _| {
                arm4(c);
                fill(c, r, K_THIS, 0x40 / 4);
                let timer = pickf(r, &[0.0, 0.5, 2.0, 10.0, -1.0]);
                let period = pickf(r, &[0.0, 1.0, 5.0, 100.0, -2.0]);
                put32(c, K_THIS + 0x20, timer);
                put32(c, K_THIS + 0x28, period);
                put32(c, RAND_N, 0);
                for i in 0..8 {
                    let v = r.next_u32();
                    put32(c, RAND_SCRIPT + 4 * i, v);
                }
                let step = rf(r);
                put32(c, GAME_GP - 0x6c24, step);
                c.f[12] = pickf(r, &[0.0, 0.0, 1.0, -3.5, 0.25]);
                if r.next_u32() % 8 == 0 {
                    c.f[12] = rf(r);
                }
                args(c, &[K_THIS]);
            },
        );
    }

    /// A random centre (ordinary and edge lanes) and radius (negative too: the clamped radius
    /// and the unclamped box), several slot indices.
    #[test]
    fn world_cache_streamer_set_view_boundary() {
        run(
            a_world_cache_streamer_set_view,
            0x003a_9658,
            SEEDS,
            &|c, r, _| {
                fill(c, r, K_CACHE - 0x100, 0x500 / 4);
                k4_q(c, r, K_INFO);
                c.f[12] = k4_f(r);
                let index = pick(r, &[0, 1]);
                args(c, &[K_CACHE, index, K_INFO]);
            },
        );
    }

    // --- The streamer view. -------------------------------------------------------------------------

    /// The camera object's mode 1 and others (the distance clamped or not), the distance below,
    /// within and above the clamp range, the near distance at its floor, in range and at its
    /// ceiling, the streamer reporting nothing, a clearance that reaches `near`, only `r`, or
    /// neither.
    #[test]
    fn game_camera_update_stream_view_boundary() {
        run(
            a_game_camera_update_stream_view,
            0x0015_ec98,
            SEEDS * 2,
            &|c, r, _| {
                arm4(c);
                app_chain(c, CAMS);
                let mode = pick(r, &[1, 1, 0, 2, 5]);
                put32(c, CAMS + 0x10, mode);
                fill(c, r, K_THIS, 0xc0 / 4);
                let dist = pickf(r, &[-5.0, 0.0, 100.0, 5000.0, 20000.0, 40000.0]);
                put32(c, K_THIS + 8, dist);
                if r.next_u32() % 8 == 0 {
                    let v = rf(r);
                    put32(c, K_THIS + 8, v);
                }
                k4_q(c, r, K_THIS + 0x20);
                let view = pick(r, &[0, 1]);
                put32(c, K_THIS + 0xb0, view);
                put32(c, GAME_GP + 0x16c8, K_HOLDER);
                put32(c, K_HOLDER, K_CACHE);
                hold_live::<World>(c, K_HOLDER);
                fill(c, r, K_CACHE, 0x400 / 4);
                for (off, of) in [
                    (0x6c68u32, [15000.0f32, 100.0, 30000.0]),
                    (0x6c64, [0.66, 1.0, 0.1]),
                    (0x6c60, [15000.0, 10.0, 0.0]),
                    (0x6c5c, [30000.0, 50.0, 1000.0]),
                ] {
                    let v = pickf(r, &of);
                    put32(c, GAME_GP - off, v);
                }
                let found = pick(r, &[0, 1, 1, 2]);
                put32(c, K_ANS_FOUND, found);
                let clear = pickf(r, &[0.0, 10.0, 100.0, 5000.0, 20000.0, 40000.0]);
                put32(c, K_ANS_CLEAR, clear);
                c.f[13] = rf(r);
                put32(c, K_REAL_SET_VIEW, 1);
                args(c, &[K_THIS]);
                // Half the seeds: the view manager is a live typed object with wrong bytes
                // behind it.
                if r.next_u32() % 2 == 1 {
                    crate::difftest::adopt_stale::<GameViewMan>(c, CAMS);
                }
            },
        );
    }

    // --- The rider camera target's angle. ----------------------------------------------------------

    /// The two direction vectors zero or not, long and short, the clamped cosine on both sides of
    /// the range, the root below and above its floor.
    #[test]
    fn rider_camera_target_v23_boundary() {
        store_f0!(t, a_rider_camera_target_v23);
        run(t, 0x0015_f780, SEEDS * 2, &|c, r, _| {
            arm4(c);
            put32(c, TARGET + TARGET_RIDER, RIDER);
            put32(c, RIDER + RIDER_STATE, STATE);
            for off in [0x20u32, 0x10] {
                match r.next_u32() % 8 {
                    0 => put_vec(c, STATE + off, [0, 0, 0, 0]),
                    1 => put_vec(c, STATE + off, [pickf(r, &[0.0, 0.01]), 0, 0, 0]),
                    _ => k4_q(c, r, STATE + off),
                }
            }
            let eps = pickf(r, &[0.0, 0.001, 1.0, 100.0, 1.0e10]);
            put32(c, GAME_GP - 0x6c50, eps);
            let half_pi = pickf(r, &[1.5707964, 1.5707964, 0.0]);
            put32(c, GAME_GP - 0x6c4c, half_pi);
            c.f[13] = rf(r);
            args(c, &[TARGET]);
            live_target(c, r, TARGET);
        });
    }

    // --- The chase algorithm's matrices. -------------------------------------------------------------

    /// The base matrix, the axes, the pitch and heading (ordinary and edge values), the first row
    /// of the product comes out; `Math_SinCos` is faked from its angle.
    fn k4_rotation_fixture(c: &mut Cpu, r: &mut Rng) {
        arm4(c);
        fill(c, r, K_THIS, 0x80 / 4);
        for i in 0..4 {
            k4_q(c, r, ROT_BASE + 0x10 * i);
        }
        k4_q(c, r, MANUAL_AXIS);
        k4_q(c, r, ROT_PITCH_AXIS);
        k4_q(c, r, WORLD_UP);
        let (pitch, heading) = (k4_f(r), k4_f(r));
        put32(c, K_THIS + 0x54, pitch);
        put32(c, K_THIS + 0x50, heading);
        k4_q(c, r, K_THIS + 0x40);
        k4_q(c, r, K_INFO + 0x10);
        c.f[13] = rf(r);
    }

    #[test]
    fn chase_camera_algorithm_rotate_by_pitch_boundary() {
        run(
            a_chase_camera_algorithm_rotate_by_pitch,
            0x0016_68b8,
            SEEDS,
            &|c, r, _| {
                k4_rotation_fixture(c, r);
                args(c, &[K_THIS, K_INFO + 0x10]);
            },
        );
    }

    /// As the rotation, with the eye (`+0x40`) in the translation row; `Mat4_ToPosQuat` is faked
    /// from every row of the matrix, so the whole matrix shows in `+0x60` / `+0x70`.
    #[test]
    fn chase_camera_build_output_view_boundary() {
        run(
            a_chase_camera_build_output_view,
            0x0016_6f90,
            SEEDS,
            &|c, r, _| {
                k4_rotation_fixture(c, r);
                args(c, &[K_THIS]);
            },
        );
    }

    /// The base view matrix, a random position and quaternion: the matrix, its translation row
    /// and the forward vector.
    fn k4_view_matrix_fixture(c: &mut Cpu, r: &mut Rng) {
        for i in 0..4 {
            k4_q(c, r, VIEW_BASE_MATRIX + 0x10 * i);
        }
        k4_q(c, r, K_THIS + 0x20);
        k4_q(c, r, K_THIS + 0x30);
    }

    /// The throwaway algorithm gets the two quads (their w lanes forced to 1), the fake output
    /// view depends on those quads, and the matrix is built from it. Pointer inputs remain
    /// live across construction; value inputs require no guest vector buffer.
    fn snap_values_a(c: &mut Cpu) {
        let ra = c.g[RA][0];
        let camera = arg(c, 0);
        let position = arg(c, 1);
        let look = arg(c, 2);
        let look = rdq(c, look);
        let position = rdq(c, position);
        let result = preview::snap_to_default_chase_view(c, camera, position, look);
        done_void(c, ra, result);
    }

    #[test]
    fn game_camera_snap_to_default_chase_view_boundary() {
        for (case, typed) in [
            a_game_camera_snap_to_default_chase_view as GuestFn,
            snap_values_a,
            a_game_camera_snap_to_default_chase_view,
        ]
        .into_iter()
        .enumerate()
        {
            run(typed, 0x0015_e050, SEEDS, &|c, r, seed| {
                arm4(c);
                fill(c, r, K_THIS, 0x100 / 4);
                k4_view_matrix_fixture(c, r);
                k4_q(c, r, K_POS);
                k4_q(c, r, K_LOOK);
                put32(
                    c,
                    SNAP_MUTATE_INPUTS,
                    if case == 2 { SNAP_MUTATION_MAGIC } else { 0 },
                );
                c.f[13] = rf(r);
                let position = if seed % 3 == 0 { K_LOOK } else { K_POS };
                args(c, &[K_THIS, position, K_LOOK]);
            });
        }
    }

    // --- The heading filter. -------------------------------------------------------------------------

    /// The filter's fixture: the algorithm (heading, last direction, history), the rig and its
    /// rider state, the travel info (speed, direction) and the constants. The speed below and
    /// above the floor; the rig's direction short (the last one is kept) or not; the product of
    /// the lengths below and above its floor; the cosine in and out of range; the rider state
    /// slowing the blend or not; the cursor anywhere in the history.
    fn k4_heading_fixture(c: &mut Cpu, r: &mut Rng) {
        arm4(c);
        fill(c, r, K_THIS, 0x440 / 4);
        put32(c, K_THIS + CA_RIG, K_RIG);
        put32(c, K_RIG, K_RVT);
        put32(c, K_RIG + 4, K_OWN);
        let d = delta(r);
        c.bus.write16(K_RVT + 0x18, d);
        put32(c, K_RVT + 0x1c, 0x0015_f680);
        k4_rig_script(c, r);
        let state = pick(r, &[0xb, 0xc, 0xd, 0xa, 0xe, 0, 0xffff_fffb]);
        put32(c, K_OWN + 0x434, state);
        k4_q(c, r, K_THIS + 0x80);
        if r.next_u32() % 3 == 0 {
            put_vec(c, K_THIS + 0x1c0, [0, 0, 0, 0]);
        } else {
            k4_q(c, r, K_THIS + 0x1c0);
        }
        let idx = pick(r, &[0, 1, 2, 3, 4, 0xffff_ffff]);
        put32(c, K_THIS + 0x37c, idx);
        for off in (0x340..0x37c).step_by(4) {
            let v = pickf(r, &[0.0, 0.1, 0.5, 1.0, -0.3, 2.0]);
            put32(c, K_THIS + off, v);
        }
        for off in [0x380u32, 0x384, 0x388] {
            let v = pickf(r, &[0.0, 0.25, 0.5, 1.0, -1.0]);
            put32(c, K_THIS + off, v);
        }
        fill(c, r, K_INFO, 0x60 / 4);
        let speed = pickf(r, &[0.0, 10.0, 30.0, 100.0, -5.0]);
        put32(c, K_INFO + 0x44, speed);
        k4_q(c, r, K_INFO + 0x20);
        for (off, of) in [
            (0x6ae0u32, [27.78f32, 0.0, 50.0]),
            (0x6adc, [0.001, 1.0e6, 0.0]),
            (0x6ad8, [1.5707964, 1.5707964, 0.0]),
            (0x6ad4, [0.1908, 0.0, 5.0]),
            (0x6ad0, [2.52, 1.0, 0.0]),
            (0x6acc, [0.0395, 0.5, 0.0]),
            (0x6ac8, [0.9555, 0.25, 1.0]),
        ] {
            let v = pickf(r, &of);
            put32(c, GAME_GP - off, v);
        }
        c.f[13] = rf(r);
        live_target(c, r, K_RIG);
    }

    #[test]
    fn chase_camera_update_chase_heading_boundary() {
        run(
            a_chase_camera_update_chase_heading,
            0x0016_2c78,
            SEEDS * 3,
            &|c, r, _| {
                k4_heading_fixture(c, r);
                args(c, &[K_THIS, K_INFO]);
            },
        );
    }

    /// With the filter's share fixed at `s` (the scale and range zero, the base `s`), one update
    /// at 60 Hz moves the heading to `heading * s + dir * (1 - s)`; two at 120 Hz do the same
    /// (`sqrt(s)` each).
    #[test]
    fn update_chase_heading_follows_the_rate() {
        let heading_after = |hz: u32, updates: u32| -> [f32; 2] {
            let mut c = crate::difftest::fresh();
            let _ = fakes::machine(&mut c, 11, 0xca31_007a, 0);
            arm4(&mut c);
            put32(&mut c, K_THIS + CA_RIG, K_RIG);
            put32(&mut c, K_RIG, K_RVT);
            put32(&mut c, K_RIG + 4, K_OWN);
            c.bus.write16(K_RVT + 0x18, 0);
            put32(&mut c, K_RVT + 0x1c, 0x0015_f680);
            put32(&mut c, K_RIGQ_N, 0);
            for i in 0..4 {
                put_vec(&mut c, K_RIGQ + 0x10 * i, [2.0f32.to_bits(), 0, 0, 0]);
            }
            put32(&mut c, K_OWN + 0x434, 0);
            put_vec(&mut c, K_THIS + 0x80, [1.0f32.to_bits(), 0, 0, 0]);
            put_vec(&mut c, K_THIS + 0x1c0, [1.0f32.to_bits(), 0, 0, 0]);
            for off in (0x340..0x38c).step_by(4) {
                put32(&mut c, K_THIS + off, 0);
            }
            put_f(&mut c, K_INFO + 0x44, 1.0);
            put_vec(&mut c, K_INFO + 0x20, [0, 1.0f32.to_bits(), 0, 0]);
            for (off, v) in [
                (0x6ae0u32, 0.0f32),
                (0x6adc, 0.001),
                (0x6ad8, 1.5707964),
                (0x6ad4, 0.0),
                (0x6ad0, 0.0),
                (0x6acc, 0.0),
                (0x6ac8, 0.25),
            ] {
                put_f(&mut c, GAME_GP - off, v);
            }
            tick::set_for_test(&mut c, hz);
            for _ in 0..updates {
                args(&mut c, &[K_THIS, K_INFO]);
                c.g[RA][0] = crate::difftest::RA as u64;
                a_chase_camera_update_chase_heading(&mut c);
            }
            [
                f32::from_bits(c.bus.read32(K_THIS + 0x80)),
                f32::from_bits(c.bus.read32(K_THIS + 0x84)),
            ]
        };
        let at_60 = heading_after(60, 1);
        assert!(
            (at_60[0] - 0.25).abs() < 1e-6 && (at_60[1] - 0.75).abs() < 1e-6,
            "{at_60:?}"
        );
        let at_120 = heading_after(120, 2);
        assert!(
            (at_120[0] - at_60[0]).abs() < 1e-4 && (at_120[1] - at_60[1]).abs() < 1e-4,
            "{at_120:?} vs {at_60:?}"
        );
    }

    // --- The shake. ----------------------------------------------------------------------------------

    /// The slots' limits and counters (below, above, negative), the timer (zero, running, spent)
    /// and the on / off words, the distances (within 150 of the eye or not), random draws.
    fn k4_shake_fixture(c: &mut Cpu, r: &mut Rng) {
        arm4(c);
        fill(c, r, K_THIS, 0x340 / 4);
        for (l, k) in [
            (0x254u32, 0x278u32),
            (0x258, 0x27c),
            (0x25c, 0x280),
            (0x284, 0x2a8),
            (0x288, 0x2ac),
            (0x28c, 0x2b0),
        ] {
            let limit = pickf(r, &[0.0, 0.5, 1.0, 100.0, -1.0]);
            let counter = pickf(r, &[0.0, 0.25, 2.0, 50.0, -0.5, 1.0]);
            put32(c, K_THIS + l, limit);
            put32(c, K_THIS + k, counter);
        }
        let timer = pickf(r, &[0.0, 0.5, 1.0, 2.0, -1.0]);
        put32(c, K_THIS + 0x2b4, timer);
        let was_on = pick(r, &[0, 1]);
        put32(c, K_THIS + 0x2ec, was_on);
        for (off, of) in [
            (0x68d0u32, [0.01f32, 0.5, 0.001, 0.0]),
            (0x68cc, [0.01, 1.0, 0.5, 0.3]),
            (0x68c8, [0.5, 1.0, 0.25, 2.0]),
            (0x68c4, [0.1, 1.0, 0.5, 2.0]),
        ] {
            let v = pickf(r, &of);
            put32(c, GAME_GP - off, v);
        }
        put32(c, RAND_N, 0);
        for i in 0..8 {
            let v = r.next_u32();
            put32(c, RAND_SCRIPT + 4 * i, v);
        }
        k4_q(c, r, K_THIS + 0x20);
        if r.next_u32() % 2 == 0 {
            k4_q(c, r, K_THIS + 0x40);
        } else {
            let pos = k4_lanes(c, K_THIS + 0x20);
            let near = pickf(r, &[10.0, 100.0, 149.0, 160.0, 500.0]);
            let eye = [
                FpuF32(pos[0].0),
                FpuF32(pos[1].0),
                FpuF32(pos[2].0),
                FpuF32(pos[3].0),
            ];
            let mut eye = eye;
            eye[0] = eye[0] + FpuF32(near);
            k4_put_lanes(c, K_THIS + 0x40, eye);
        }
        for reg in 12..15 {
            c.f[reg] = pickf(r, &[0.5, 1.0, 3.0, 0.0, -2.0, 10.0]);
            if r.next_u32() % 10 == 0 {
                c.f[reg] = rf(r);
            }
        }
        let on = pick(r, &[0, 0, 1]);
        let near = pick(r, &[0, 1]);
        args(c, &[K_THIS, on, near]);
    }

    #[test]
    fn chase_camera_algorithm_apply_shake_boundary() {
        run(
            a_chase_camera_algorithm_apply_shake,
            0x0016_5938,
            SEEDS * 4,
            &|c, r, _| k4_shake_fixture(c, r),
        );
    }

    // --- The rider reset. -----------------------------------------------------------------------------

    /// The rider matches or not (the existing fixture); the rig's quads (methods at `+0x20` and
    /// `+0x18`: the script), the algorithm's methods 13 (the jump fake: its float), 5 and 8, the
    /// zero vector, world up and the constants.
    #[test]
    fn chase_camera_algorithm_reset_for_rider_boundary() {
        run(
            a_chase_camera_algorithm_reset_for_rider,
            0x0016_6c60,
            SEEDS,
            &|c, r, _| {
                reset_fixture(c, r);
                arm4(c);
                put32(c, P_CTL, P_RVT);
                for off in [0x18u32, 0x20] {
                    let d = delta(r);
                    c.bus.write16(P_RVT + off, d);
                    put32(c, P_RVT + off + 4, 0x0015_f680);
                }
                k4_rig_script(c, r);
                let d = delta(r);
                c.bus.write16(P_VT3 + 0x68, d);
                put32(c, P_VT3 + 0x6c, 0x0015_f700);
                let d = delta(r);
                c.bus.write16(P_VT3 + 0x40, d);
                put32(c, P_VT3 + 0x44, 0x0015_f6e0);
                let (jump, air) = (rf(r), rf(r));
                put32(c, ANS_JUMP, jump);
                put32(c, ANS_AIR, air);
                k4_q(c, r, WORLD_UP);
                k4_q(c, r, DEFAULT_LOOK_AT);
                let k = rf(r);
                put32(c, GAME_GP - 0x68a0, k);
                fill(c, r, P_THIS + 0x340, 0x40 / 4);
            },
        );
    }

    // --- The constructor and the initialisation. -------------------------------------------------------

    /// The garbage camera (every store shows), the three controllers allocated and constructed
    /// from the fakes (the pool's pointers go to `+0xa4`, `+0xa8`, `+0xac`), world up and the
    /// manual axis copied.
    #[test]
    fn game_camera_ctor_boundary() {
        store_v0!(t, a_game_camera_ctor);
        run(t, 0x0015_dc70, SEEDS, &|c, r, _| {
            arm4(c);
            fill(c, r, K_THIS, 0x4c0 / 4);
            put32(c, K_ALLOC_N, 0);
            k4_q(c, r, WORLD_UP);
            k4_q(c, r, MANUAL_AXIS);
            let a1 = pick(r, &[0, 1, 2, 7]);
            args(c, &[K_THIS, a1]);
        });
    }

    /// The application chain with the viewports (`app + 0xb0`, one per rider) and the game's
    /// rider table (`game + 0xc`), the camera's controllers (a manual, a chase one whose target
    /// the real `SetTarget` replaces, a script one), the rider index 0, 1 and others, the three
    /// view parameters.
    #[test]
    fn game_camera_init_boundary() {
        run(a_game_camera_init, 0x0015_de60, SEEDS, &|c, r, _| {
            arm4(c);
            app_chain(c, CAMS);
            fill(c, r, K_THIS, 0x4c0 / 4);
            fill(c, r, APP + 0xb0, 8);
            put32(c, GAME + 0xc, K_INFO);
            fill(c, r, K_INFO + 0x20, 0x20 / 4);
            put32(c, K_ALLOC_N, 0);
            put32(c, K_THIS + CAM_CONTROLLER_A, K_CTLA);
            put32(c, K_THIS + CAM_CONTROLLER_B, K_CTLB);
            put32(c, K_THIS + CAM_CONTROLLER_C, K_RIG);
            fill(c, r, K_CTLA, 8);
            fill(c, r, K_CTLB, 8);
            fill(c, r, K_RIG, 8);
            // The chase controller's old target (nothing, or an object to delete).
            let old = pick(r, &[0, K_OWN]);
            put32(c, K_CTLB + CC_TARGET, old);
            let index = pick(r, &[0, 1, 2, 3, 0xffff_ffff]);
            for i in 0..3 {
                c.f[12 + i] = k4_f(r);
            }
            args(c, &[K_THIS, index]);
        });
    }

    // --- The camera's view. ------------------------------------------------------------------------------

    /// The controllers (the current one and the chase one, equal or not), a list of one to three
    /// nodes (the first algorithm the script one or not, the count one or not, the weights above
    /// and below the floor, the field-of-view weights zero or not), the algorithms' views (the
    /// real `GetView` from random quads) and eyes (the rig fake), the view base matrix, the
    /// field-of-view words and bounds, the painter's float.
    fn k4_view_fixture(c: &mut Cpu, r: &mut Rng) {
        arm4(c);
        fill(c, r, K_THIS, 0x180 / 4);
        for i in 0..4 {
            k4_q(c, r, VIEW_BASE_MATRIX + 0x10 * i);
        }
        k4_q(c, r, MANUAL_AXIS);
        k4_q(c, r, DEFAULT_LOOK_AT);
        k4_rig_script(c, r);
        put32(c, K_THIS + 0xa0, K_CTLA);
        let chase = pick(r, &[K_CTLA, K_CTLA, K_CTLB]);
        put32(c, K_THIS + 0xa8, chase);
        put32(c, K_CTLA + 8, K_LIST);
        let nodes = pick(r, &[1, 2, 3]);
        let count = pick(r, &[1, 2, 3, 2]);
        put32(c, K_LIST, K_NODE);
        put32(c, K_LIST + 4, count);
        let weights = [0.0f32, 0.5, 1.0, 2.0, -1.0];
        for i in 0..3u32 {
            let node = K_NODE + 0x20 * i;
            let alg = K_ALG + 0x100 * i;
            put32(c, node, alg);
            let w2 = pickf(r, &[0.0, 0.5, 1.0, 2.0]);
            put32(c, node + 4, w2);
            let w1 = pickf(r, &weights);
            put32(c, node + 0xc, w1);
            let next = if i + 1 < nodes {
                K_NODE + 0x20 * (i + 1)
            } else {
                0
            };
            put32(c, node + 0x14, next);
            fill(c, r, alg, 0x100 / 4);
            for off in [0u32, 4, 8] {
                let v = k4_f(r);
                put32(c, alg + off, v);
            }
            let tag = pick(r, &[0x4a, 0x4a, 0x29, 7, 9]);
            put32(c, alg + 0xc, tag);
            put32(c, alg + 0x10, K_AVT);
        }
        for (off, fnp) in [(0x10u32, 0x0016_73a0u32), (0x30, 0x0015_f680)] {
            let d = pick(r, &[0, 0, 0x10, 0xffff_fff0]);
            c.bus.write16(K_AVT + off, d as u16);
            put32(c, K_AVT + off + 4, fnp);
        }
        let min = pickf(r, &[0.0, 0.001, 0.75]);
        put32(c, GAME_GP - 0x6c70, min);
        let rider = pick(r, &[0, 1]);
        put32(c, K_THIS + 0x18, rider);
        for (off, of) in [
            (0xcu32, [1.0f32, 5.0, 100.0]),
            (0x10, [0.0, 1.0, 2.0]),
            (0x14, [3.0, 10.0, 100.0]),
        ] {
            let v = pickf(r, &of);
            put32(c, K_THIS + off, v);
        }
        let v = pickf(r, &[0.5, 1.0, 100.0, -5.0, 3.0]);
        put32(c, K_ANS_CAM, v);
        let v = k4_f(r);
        put32(c, GAME_GP - 0x6c6c, v);
        c.f[13] = rf(r);
        args(c, &[K_THIS]);
    }

    #[test]
    fn game_camera_compute_view_boundary() {
        run(
            a_game_camera_compute_view,
            0x0015_e668,
            SEEDS * 5,
            &|c, r, _| k4_view_fixture(c, r),
        );
    }

    /// Typed only: at 120 Hz the kept share is `k^(60/120)` (with the angle limit out of play:
    /// the length floor is huge, so the angle is 0 and the share is not limited); at 60 it is `k`.
    #[test]
    fn smooth_pitch_share_follows_the_rate() {
        for hz in [60u32, 120] {
            let mut c = crate::difftest::fresh();
            let mut r = fakes::machine(&mut c, 5, 0xca31_0090, 0);
            smooth_pitch_fixture(&mut c, &mut r, 0);
            put_f(&mut c, S3_THIS + 0x54, 2.0);
            put_f(&mut c, S3_THIS + 0x1d8, 1.0);
            put_f(&mut c, GAME_GP - 0x68c0, 1.0e30);
            for (i, v) in [1000.0f32, 1000.0, 0.25, 0.25].into_iter().enumerate() {
                c.f[12 + i] = v.to_bits();
            }
            tick::set_for_test(&mut c, hz);
            args(&mut c, &[S3_THIS]);
            a_chase_camera_algorithm_smooth_pitch(&mut c);
            let k = if hz == 60 {
                fc(0.25)
            } else {
                keep_per_tick(&mut c, fc(0.25))
            };
            let want = k * fc(1.0) + (FpuF32::ONE - k) * fc(2.0);
            assert_eq!(c.bus.read32(S3_THIS + 0x54), want.0, "rate {hz}");
            if hz == 120 {
                assert_eq!(k.0, fc(0.5).0);
            }
        }
    }
}
